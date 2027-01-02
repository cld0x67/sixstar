//! The window's sentences for what the engine reports. An engine error's own text never reaches the
//! window: it goes to the terminal, and each value here has one sentence of its own.

#![cfg_attr(
    not(any(target_os = "linux", windows)),
    allow(
        dead_code,
        clippy::allow_attributes,
        reason = "the sentences of the system check and the start, which macOS has not yet"
    )
)]

use std::io;
use std::path::Path;
use std::time::SystemTime;

#[cfg(any(target_os = "linux", windows))]
use crate::engine::builds::InstallError;
#[cfg(any(target_os = "linux", windows))]
use crate::engine::builds::LookupError;
#[cfg(any(target_os = "linux", windows))]
use crate::engine::builds::StartError as BuildsStartError;
use crate::engine::fetch::FetchError;
#[cfg(any(target_os = "linux", windows))]
use crate::engine::find::join::JoinError;
use crate::engine::find::{Character, Gone, Stop};
#[cfg(target_os = "linux")]
use crate::engine::hardware;
#[cfg(any(target_os = "linux", windows))]
use crate::engine::hardware::{
    CpuFeature, Feature, Maker, NamespaceRule, PYTHON, Problem, SOUND_PROGRAMS,
};
#[cfg(any(target_os = "linux", windows))]
use crate::engine::launch;
#[cfg(any(target_os = "linux", windows))]
use crate::engine::list::{CardMaker, System};
use crate::engine::list::{Date, Destination, Fault, Recompile, Refused, Setting};
#[cfg(any(target_os = "linux", windows))]
use crate::engine::move_in::{List, SaveRow};
use crate::engine::preset::{self, Short};
use crate::engine::request::Site;
#[cfg(any(target_os = "linux", windows))]
use crate::engine::setup::OtherCards;
#[cfg(any(target_os = "linux", windows))]
use crate::engine::setup::{self, SetupError};
#[cfg(any(target_os = "linux", windows))]
use crate::engine::state::LogError;
use crate::engine::state::history;
use crate::engine::state::{FolderError, Recovered, SourceError, StartError, Unreadable};
#[cfg(any(target_os = "linux", windows))]
use crate::engine::steam;
#[cfg(any(target_os = "linux", windows))]
use crate::engine::storage;
use crate::engine::update::{
    Checked, Installation, LauncherError, PackageManager, RelaunchError, ReplaceError, Unclear,
};
use crate::engine::watch;
#[cfg(target_os = "linux")]
use crate::engine::{audio, sandbox};
#[cfg(any(target_os = "linux", windows))]
use crate::ui::screen::SteamLine;
use crate::ui::screen::{
    Access, BuildOffer, BuildWork, Fence, Given, Offered, Platform, Progress, Section, Source,
    SourceKind, StorageClear, StorageKind, UntestedCard, Which,
};
use crate::ui::view::printable;

/// For whatever has no sentence of its own: the launcher's own fault.
pub(crate) const FAULT: &str = "Internal error. Send the report from Logs.";
/// The terminal's line of a start whose window is already open.
// PLACEHOLDER(copy)
pub const ALREADY_OPEN: &str = "SixStar is already open.";
pub(crate) const NOT_SAVED: &str = "Couldn't save changes.";
/// Beside the data folder when the folder the person chose could not be written to the settings,
/// which leave the data folder as it was.
pub(crate) const DATA_FOLDER_NOT_SAVED: &str = "Couldn't save the data folder.";

pub(crate) const NO_GAME_FOLDER: &str = "No game files found.";
pub(crate) const UNREADABLE_CONFIG: &str = "Can't read the game's config file.";
pub(crate) const SEVERAL_FOLDERS: &str = "Multiple game folders found.";
pub(crate) const SEVERAL_EXES: &str = "Multiple exes found.";
pub(crate) const SEVERAL_NAMING: &str = "Multiple game folders use this exe.";
pub(crate) const STOPPED_WITH_MATCH: &str =
    "Too many files to search them all. More matches may exist.";
pub(crate) const UNREADABLE_NEARBY: &str = "Not found; a nearby folder can't be read.";

/// No match, because the search stopped early; `other` is the slot that stayed empty.
pub(crate) fn stopped_without_match(other: Which) -> String {
    let other = match other {
        Which::Folder => "folder",
        Which::Exe => "exe",
    };
    format!("Too many files to search them all. No {other} found.")
}

const GIB: u64 = 1 << 30;
const MIB: u64 = 1 << 20;
const NO_BREAK_SPACE: char = '\u{a0}';
const TURN_SANDBOX_OFF: &str = "or turn the sandbox off in Settings > Proton.";

/// Which way an amount that falls between two shown values goes.
#[derive(Clone, Copy)]
enum Round {
    /// What there is: never more than is there.
    Down,
    /// What is needed: never less than it takes.
    Up,
}

/// The permanent line of a system where the game runs without a sandbox; `None` on Linux,
/// where it runs in one.
pub(crate) fn no_sandbox(platform: Platform) -> Option<String> {
    let system = system_name(platform)?;
    Some(format!(
        "No sandbox on {system}: the game can read and change all your files."
    ))
}

/// The permanent line while the sandbox does not hold the game, or will not at the next start.
pub(crate) fn sandbox_line(fence: Fence) -> &'static str {
    match fence {
        Fence::On => "",
        Fence::Off => "Sandbox off: the game can read and change all your files.",
        Fence::OnNext => {
            "This game runs without the sandbox: it can read and change all your files."
        }
        Fence::OffNext => {
            "Sandbox off from the next start: the game can then read and change all your files."
        }
    }
}

/// The tip of the sandbox's switch: what the game reaches as things are.
pub(crate) fn sandbox_tip(fence: Fence) -> &'static str {
    match fence {
        Fence::On => "The game sees only its folders and extra folders.",
        Fence::Off => "The game can read and change all your files.",
        Fence::OnNext => "Next start: it can read and change all your files.",
        Fence::OffNext => "Next start: this game stays in the sandbox.",
    }
}

/// The tip of the switch for `access`: what the game gets as things are. The switch counts only in
/// the sandbox, and only for a game started since.
pub(crate) fn access_tip(
    access: Access,
    on: bool,
    sandbox_off: bool,
    given: Option<&Given>,
) -> &'static str {
    match (given.map(|given| given.uses(access)), on || sandbox_off) {
        (Some(true), false) => return "Counts from the next start: this game can still use it.",
        (Some(false), true) => return "Counts from the next start: this game can't use it.",
        (Some(_) | None, _) if sandbox_off => return "The sandbox is off, so the game can use it.",
        (Some(_) | None, _) => {}
    }
    match (access, on) {
        (Access::Sound, true) => "The game plays sound.",
        (Access::Sound, false) => "The game stays silent.",
        (Access::Controller, true) => {
            "The game sees controllers plugged in before Play, no later ones."
        }
        (Access::Controller, false) => "The game sees no controllers.",
        (Access::Network, true) => "The game can go online.",
        (Access::Network, false) => "The game can't go online.",
        (Access::Microphone, true) => "The game can hear your microphone.",
        (Access::Microphone, false) => "The game can't hear your microphone.",
    }
}

/// The tip on whether the game may write to the extra folder `path`, as things are.
pub(crate) fn folder_tip(
    path: &Path,
    writable: bool,
    sandbox_off: bool,
    given: Option<&Given>,
) -> &'static str {
    let writes = writable || sandbox_off;
    match given.map(|given| given.writes(path)) {
        Some(Some(true)) if !writes => "Next start.",
        Some(given) if given != Some(writes) => "Next start.",
        _ if sandbox_off => "Sandbox off, so writable.",
        _ if writable => "Can edit or delete files.",
        _ => "The game can read only.",
    }
}

/// The permanent mark of a system nobody played the game on through SixStar; `None` on Linux.
pub(crate) fn untested_system(platform: Platform) -> Option<String> {
    system_name(platform).map(|system| format!("Untested on {system}."))
}

/// The mark beside a graphics card nobody played the game with on Linux.
pub(crate) fn untested_card(_card: UntestedCard) -> String {
    "Untested card".to_owned()
}

fn system_name(platform: Platform) -> Option<&'static str> {
    match platform {
        Platform::Linux => None,
        Platform::Windows => Some("Windows"),
        Platform::MacOs => Some("macOS"),
    }
}

/// In the slot whose Choose found no window of the system's to choose in: the path box stands
/// there instead.
#[cfg(not(target_os = "linux"))]
pub(crate) const CHOOSER_UNOPENED: &str = "The file window didn't open. Type the path instead.";

/// Beside Play on macOS, where the game's start comes after this version.
#[cfg(not(any(target_os = "linux", windows)))]
pub(crate) const MAC_PORT_STEPS: &str = "Playing on macOS comes in a later \
                                         version. Until then, a macOS port of larp runs the game \
                                         with CrossOver Preview, Rosetta 2 and Apple's Command \
                                         Line Tools.";

/// Beside the shader-heap advice once its fix did not run or did not hold: the command that does
/// it by hand.
#[cfg(windows)]
pub(crate) fn heap_by_hand(command: &str) -> String {
    format!(
        "The shader heap wasn't raised. Run this in a terminal opened as \
         administrator: {command}"
    )
}

/// One sentence for each thing the system check finds.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn problem(problem: &Problem) -> String {
    use Round::{Down, Up};
    match problem {
        Problem::NoGraphicsCard => "No ray-tracing graphics card found.".to_owned(),
        Problem::NoVulkanLoader { package } => match package {
            Some(package) => {
                format!("Vulkan is missing on your system. Install {package} and retry.")
            }
            None => "Vulkan is missing on your system. Install it and retry.".to_owned(),
        },
        Problem::NoGraphicsDriver {
            maker: Maker::Other,
            installed: false,
            ..
        } => "Your graphics card has no usable driver. Install its maker's driver and retry."
            .to_owned(),
        Problem::NoGraphicsDriver {
            maker,
            installed: false,
            package,
            headers,
        } => {
            let maker = maker_name(*maker);
            let fix = match (package, headers) {
                (Some(package), Some(headers)) => {
                    format!("Install {package} and {headers}, then retry.")
                }
                (Some(package), None) => format!("Install {package} and retry."),
                (None, _) => format!("Install {maker}'s driver and retry."),
            };
            format!("Your {maker} card has no usable driver. {fix}")
        }
        Problem::NoGraphicsDriver {
            maker,
            installed: true,
            ..
        } => format!(
            "Your {}'s driver is installed but not running. Restart your computer.",
            card_of(*maker)
        ),
        Problem::GraphicsDriverCrashed { .. } => "Your graphics driver crashed. Restart your \
                                                  computer, and update the driver if it happens \
                                                  again."
            .to_owned(),
        Problem::GraphicsDriverHung { after } => format!(
            "Your graphics driver didn't respond for {} seconds. Restart your computer.",
            after.as_secs()
        ),
        Problem::GraphicsDriverRefused { .. } => "Your graphics driver couldn't list your cards. \
                                                  Restart your computer, and reinstall the driver \
                                                  if it happens again."
            .to_owned(),
        Problem::CardLacks {
            card,
            features,
            old_driver: Some(old),
        } if !features.is_empty() => format!(
            "Your {card} needs driver {} or newer ({} installed).",
            old.needed, old.found
        ),
        Problem::CardLacks {
            card,
            features,
            old_driver: None,
        } => match features.first() {
            Some(feature) => format!(
                "Your {card} can't run the game: it lacks {}.",
                feature_name(*feature)
            ),
            None => FAULT.to_owned(),
        },
        Problem::TooLittleVideoMemory {
            card,
            found,
            needed,
        } => format!(
            "Your {card} has {} of video memory, but the game needs {}. No setting gets around \
             this.",
            size(*found, Down),
            size(*needed, Up)
        ),
        Problem::TooLittleMemory { found, needed } => format!(
            "This computer has {} of RAM, but the game needs {}. No setting gets around this.",
            size(*found, Down),
            size(*needed, Up)
        ),
        Problem::NoWaylandSession => {
            format!("The sandbox needs a Wayland session. Log in to one, {TURN_SANDBOX_OFF}")
        }
        Problem::FlatpakSandbox { steam: true } => {
            "To play, open SixStar outside Flatpak Steam’s sandbox.".to_owned()
        }
        Problem::FlatpakSandbox { steam: false } => {
            "To play, open SixStar outside the Flatpak sandbox.".to_owned()
        }
        Problem::MissingProgram { program, package } => missing_program(program, *package),
        Problem::OldProgram {
            program: PYTHON,
            found,
            package,
            ..
        } => match package {
            Some(package) => format!(
                "Python 3.10 or newer is required ({found} installed). Update {package} and retry."
            ),
            None => format!(
                "Python 3.10 or newer is required ({found} installed). Update it and retry."
            ),
        },
        Problem::OldProgram {
            program: "pipewire",
            found,
            ..
        } => format!(
            "The sandbox needs PipeWire 0.3.52 or newer ({found} installed). Update PipeWire, \
             {TURN_SANDBOX_OFF}"
        ),
        Problem::CardLacks { .. } | Problem::OldProgram { .. } => FAULT.to_owned(),
        Problem::PlainPulseAudio { .. } => format!(
            "The sandbox needs PipeWire 0.3.52 or newer, not PulseAudio. Replace PulseAudio with \
             pipewire-pulse, {TURN_SANDBOX_OFF}"
        ),
        Problem::NamespacesForbidden { rule, .. } => match rule {
            NamespaceRule::AppArmor => "AppArmor blocks the sandbox.".to_owned(),
            NamespaceRule::Kernel => "Your system blocks user namespaces for the sandbox. Allow \
                                      them for bubblewrap."
                .to_owned(),
        },
        Problem::TooLittleSpace {
            needed, missing, ..
        } => too_little_space(*needed, *missing),
        Problem::NvidiaModesetOff => format!(
            "The sandbox needs NVIDIA's kernel mode setting, which is off. Add \
             nvidia-drm.modeset=1 to the kernel's command line and restart, {TURN_SANDBOX_OFF}"
        ),
        Problem::NvidiaDeviceMissing { node } => format!(
            "The sandbox needs NVIDIA's device {}, which is missing. Restart the \
             computer, {TURN_SANDBOX_OFF}",
            node.display()
        ),
        Problem::NvidiaDeviceLocked { node } => format!(
            "The sandbox can't open NVIDIA's device {}, which only a group of \
             users may open. Set the nvidia module's NVreg_DeviceFileMode to 0666 and restart, \
             {TURN_SANDBOX_OFF}",
            node.display()
        ),
        Problem::CardsUnknown { .. } => {
            "Couldn't detect your graphics card, so no preset was picked for it.".to_owned()
        }
        Problem::UnusedCard {
            maker,
            installed: false,
            package,
            ..
        } => {
            let fix = match package {
                Some(package) => format!("Install {package} to use it."),
                // The form for a computer whose package name is unknown.
                None => format!("Install {}'s driver to use it.", maker_name(*maker)),
            };
            format!(
                "The game will run on integrated graphics: your {} has no driver. {fix}",
                card_of(*maker)
            )
        }
        Problem::UnusedCard {
            maker,
            installed: true,
            ..
        } => format!(
            "The game will run on integrated graphics: your {}'s driver isn't running. Restart \
             your computer to use it.",
            card_of(*maker)
        ),
        Problem::OldGraphicsDriver(old) => format!(
            "The game needs graphics driver {} or newer ({} installed).",
            old.needed, old.found
        ),
        Problem::PartialRayTracing { card } => format!(
            "Your {card} supports only part of the game's ray tracing, so indirect light looks dark."
        ),
        Problem::LowVideoMemory {
            card,
            found,
            recommended,
        } => format!(
            "Your {card} has {} of video memory, less than the recommended {}. A lighter preset was \
             picked.",
            size(*found, Down),
            size(*recommended, Up)
        ),
        Problem::LowMemory { found, tight } => format!(
            "This computer has {} of RAM. The game runs smoother with more than {}. Close other \
             programs before playing.",
            size(*found, Down),
            size(*tight, Down)
        ),
        Problem::LowSpaceForShaders { left, needed } => format!(
            "Only {} will be free after the download, and shaders need up to {}. Free {} more.",
            size(*left, Down),
            size(*needed, Up),
            size(needed.saturating_sub(*left), Up)
        ),
        Problem::NoNtsync { old_kernel: true } => {
            "The game runs faster on Linux 6.14 or newer.".to_owned()
        }
        Problem::NoNtsync { old_kernel: false } => "The game runs faster with ntsync.".to_owned(),
        Problem::NoDesktopPortal { package } => no_portal(*package),
        Problem::FaultyNvidiaDriver { found, wanted } => format!(
            "Your NVIDIA driver is {found}, on which the game crashes and hangs \
             more often. Update to {wanted} or newer."
        ),
        Problem::FullNvidiaShaderCache { folder, size: held } => format!(
            "NVIDIA's shader cache in {} has grown to {}, and past 4 GB the game \
             stutters again. Delete the folder; the next start builds it anew.",
            folder.display(),
            size(*held, Down)
        ),
        Problem::HdrOnNvidia => "HDR is untested on NVIDIA cards. Turn it on \
                                 only where your desktop shows HDR."
            .to_owned(),
        Problem::NoVisualCppRuntime { missing } => format!(
            "Microsoft's Visual C++ runtime is missing ({}). Install the \
             Microsoft Visual C++ 2015-2022 Redistributable (x64).",
            missing.join(", ")
        ),
        Problem::IncompleteLarp { missing } => format!(
            "larp's folder is missing {missing}. Restore it in Windows Security \
             > Protection history."
        ),
        Problem::CapabilitiesUnknown { card } => format!(
            "Windows couldn't say whether the {card} has everything the game \
             needs. larp checks again when it starts."
        ),
        Problem::ProcessorLacks { missing } => format!(
            "Your processor lacks {}, which this build needs. Choose another build.",
            cpu_feature_names(missing)
        ),
        Problem::DriverBefore2025 { maker, found } => format!(
            "Your {maker} driver {found} is from before 2025. Install the newest one from {maker}.",
            maker = maker_name(*maker)
        ),
        Problem::ReBarOff => "Resizable BAR is off. Turn on Above 4G Decoding and Re-Size BAR in \
                              your computer's BIOS."
            .to_owned(),
        Problem::GameModeOff => {
            "Game Mode is off. Turn it on in Settings > Gaming > Game Mode.".to_owned()
        }
        Problem::LowCommitRoom { free, needed } => format!(
            "Programs can use only {} more memory, and the game may need {}. Close other \
             programs or raise the page file.",
            size(*free, Down),
            size(*needed, Up)
        ),
        // FIX stands beside it.
        Problem::SmallShaderHeap {
            found,
            wanted,
            larp: Some(_),
        } => format!(
            "NVIDIA's driver gives larp a {found} MB shader heap, which can \
             crash the game after loading. Raise it to {wanted} MB: Windows asks for \
             administrator rights once."
        ),
        // Another program's profile is not SixStar's to change: no button.
        Problem::SmallShaderHeap {
            found, larp: None, ..
        } => format!(
            "NVIDIA's driver gives larp a {found} MB shader heap through \
             another program's profile, which can crash the game after loading."
        ),
        Problem::NotHighPerformance { larp } => format!(
            "Windows may start the game on the graphics built into the \
             processor. Set {} to High performance in Settings > System > Display > Graphics.",
            larp.display()
        ),
        Problem::PageFileOff => "Windows has no page file, so the game can run \
                                 out of memory. Set the page file to System managed size."
            .to_owned(),
        Problem::SmallPageFile { maximum, wanted } => format!(
            "The page file can grow to {}, and the game may need {}. Set it to \
             System managed size.",
            size(*maximum, Down),
            size(*wanted, Up)
        ),
        Problem::PageFileDriveFull { free, wanted } => format!(
            "The page file's drive has {} free, and the game may need {} there. \
             Free {} more.",
            size(*free, Down),
            size(*wanted, Up),
            size(wanted.saturating_sub(*free), Up)
        ),
        Problem::GpuSchedulingOff => "Hardware-accelerated GPU scheduling is off. Turn it on in \
                                      Settings > System > Display > Graphics."
            .to_owned(),
        Problem::OldDriverForDlss { found, wanted } => format!(
            "Your NVIDIA driver is {found}. Update to {wanted} or newer for \
             DLSS 4 frame generation and fewer driver resets."
        ),
    }
}

/// The sentence of a missing desktop portal. Without the distribution's own package name it names
/// the portal's own one, which every distribution carries.
pub(crate) fn no_portal(package: Option<&str>) -> String {
    format!(
        "The file chooser needs {}. Until it's installed, type the path.",
        // The form for a computer whose package name is unknown.
        package.unwrap_or("xdg-desktop-portal")
    )
}

/// The sentence in a path box whose desktop chooser failed before answering with a file.
#[cfg(target_os = "linux")]
pub(crate) const CHOOSER_FAILED: &str = "The file chooser failed. Type the path instead.";

/// The sentence in a path box whose desktop chooser answered with no local file.
#[cfg(target_os = "linux")]
pub(crate) const CHOOSER_NO_LOCAL_FILE: &str = "The file chooser didn't return a local file.";

#[cfg(any(target_os = "linux", windows))]
fn missing_program(program: &str, package: Option<&str>) -> String {
    let need = match program {
        "bwrap" => "The sandbox needs bubblewrap.",
        PYTHON => "Python 3.10 or newer is required.",
        _ if SOUND_PROGRAMS.contains(&program) => {
            return match package {
                Some(package) => {
                    format!("Game sound needs {program}. Install {package} and retry.")
                }
                None => format!("Game sound needs {program}. Install it and retry."),
            };
        }
        _ => return FAULT.to_owned(),
    };
    match package {
        Some(package) => format!("{need} Install {package} and retry."),
        None => format!("{need} Install it and retry."),
    }
}

#[cfg(any(target_os = "linux", windows))]
fn maker_name(maker: Maker) -> &'static str {
    match maker {
        Maker::Amd => "AMD",
        Maker::Nvidia => "NVIDIA",
        Maker::Intel => "Intel",
        Maker::Other => "its maker",
    }
}

/// "AMD card", or "graphics card" for a maker without a name.
#[cfg(any(target_os = "linux", windows))]
fn card_of(maker: Maker) -> String {
    match maker {
        Maker::Other => "graphics card".to_owned(),
        maker => format!("{} card", maker_name(maker)),
    }
}

#[cfg(any(target_os = "linux", windows))]
fn feature_name(feature: Feature) -> &'static str {
    match feature {
        Feature::Vulkan13 => "Vulkan 1.3",
        Feature::Direct3D12 => "Direct3D 12",
        Feature::FeatureLevel12 => "Direct3D 12 feature level 12",
        Feature::Barycentrics => "barycentric shading",
        Feature::MeshShaders => "mesh shaders",
        Feature::ShaderModel66 => "shader model 6.6",
        Feature::RayTracing => "ray tracing",
    }
}

#[cfg(any(target_os = "linux", windows))]
fn cpu_feature_name(feature: CpuFeature) -> &'static str {
    match feature {
        CpuFeature::Avx2 => "AVX2",
        CpuFeature::Bmi1 => "BMI1",
        CpuFeature::Bmi2 => "BMI2",
        CpuFeature::Fma => "FMA",
        CpuFeature::Lzcnt => "LZCNT",
        CpuFeature::Movbe => "MOVBE",
        CpuFeature::F16c => "F16C",
        CpuFeature::Xsave => "XSAVE",
    }
}

#[cfg(any(target_os = "linux", windows))]
fn cpu_feature_names(features: &[CpuFeature]) -> String {
    let names: Vec<&'static str> = features
        .iter()
        .map(|feature| cpu_feature_name(*feature))
        .collect();
    names.join(", ")
}

/// "7.8 GB" with one decimal, or "512 MB" under one; counted in powers of two, as memory is sold.
/// An amount there is, such as the bytes a download kept: never more than is there.
pub(crate) fn amount(bytes: u64) -> String {
    size(bytes, Round::Down)
}

/// The share of `total` that `done` is, in percent and rounded down, so that 100 stands only once
/// all is done; 0 of an unknown total.
pub(crate) fn share_percent(done: u64, total: u64) -> u8 {
    let percent = (u128::from(done.min(total)) * 100)
        .checked_div(total.into())
        .unwrap_or(0);
    u8::try_from(percent).unwrap_or(100)
}

fn size(bytes: u64, round: Round) -> String {
    let count = |part: u128, of: u128| match round {
        Round::Down => part / of,
        Round::Up => part.div_ceil(of),
    };
    let mebibytes = count(bytes.into(), MIB.into());
    if mebibytes < 1024 {
        return format!("{mebibytes}{NO_BREAK_SPACE}MB");
    }
    // Tenths of a gibibyte, counted without the rounding of a tenth's own size.
    let tenths = count(u128::from(bytes) * 10, GIB.into());
    format!("{}.{}{NO_BREAK_SPACE}GB", tenths / 10, tenths % 10)
}

/// The sentence for a picked path the search could not use; `None` for a search that was stopped,
/// which a newer one answers for.
pub(crate) fn stop(stop: &Stop, which: Which) -> Option<String> {
    let thing = match which {
        Which::Folder => "folder",
        Which::Exe => "file",
    };
    Some(match stop {
        Stop::Refused(refused) => match refused.character {
            Character::Colon => format!(
                "{} holds a colon. Rename it, or move the game somewhere else.",
                shown_path(&refused.path, None)
            ),
            other => format!(
                "Can't pass a path with {} to larp. Rename that folder, or move the game \
                 somewhere else.",
                character(other)
            ),
        },
        Stop::Missing(_) => match which {
            Which::Folder => "Folder not found.".to_owned(),
            Which::Exe => "File not found.".to_owned(),
        },
        Stop::Unreadable {
            kind: std::io::ErrorKind::PermissionDenied,
            ..
        } => format!("No permission to read {thing}."),
        Stop::Unreadable { .. } => format!("Can't read {thing}."),
        Stop::NotAFolder(_) => "This is not a folder.".to_owned(),
        Stop::ExeIsFolder(_) => "This is not the game's exe.".to_owned(),
        Stop::ExeIsEmpty(_) => "This file is empty.".to_owned(),
        Stop::NotAProgram(_) => "This is not a Windows program.".to_owned(),
        Stop::IsSixStar(_) => "This is SixStar itself. Choose the game's program.".to_owned(),
        Stop::Cancelled => return None,
    })
}

fn character(character: Character) -> &'static str {
    match character {
        Character::Quote => "a double quote",
        Character::Percent => "a percent sign",
        Character::LineBreak => "a line break",
        Character::Colon => "a colon",
    }
}

/// Why the launcher's folders cannot be opened.
pub(crate) fn start_error(error: &StartError, home: Option<&Path>) -> String {
    use crate::engine::state::DataFolderError as Data;
    let choose = "Choose a different one in Settings.";
    match error {
        StartError::DataFolder(Data::NotAbsolute { .. }) if cfg!(windows) => {
            "The data folder needs a full path, starting with a drive such as \
             C:\\. Choose it again in Settings."
                .to_owned()
        }
        StartError::DataFolder(Data::NotAbsolute { .. }) => {
            "The data folder needs a full path, starting with /. Change it in Settings.".to_owned()
        }
        StartError::DataFolder(Data::NotAFolder { .. }) => {
            format!("The data folder is a file. {choose}")
        }
        // D3.
        StartError::DataFolder(
            Data::IsGameFolder { .. }
            | Data::InsideGameFolder { .. }
            | Data::ContainsGameFolder { .. },
        ) => format!("The data folder can't be in or around the game folder. {choose}"),
        // J5.
        StartError::DataFolder(Data::ContainsGameExe { .. }) => GAME_IN_DATA_FOLDER.to_owned(),
        // No row of window-sentences covers a data folder in the place of the game exe itself:
        // rare. The benchmark's own refusal never reaches the window.
        StartError::DataFolder(Data::InsideGameExe { .. }) | StartError::NotUsed { .. } => {
            FAULT.to_owned()
        }
        StartError::DataFolder(Data::OverlapsConfigFolder { .. }) => {
            format!("The data folder can't overlap SixStar's settings folder. {choose}")
        }
        StartError::DataFolder(Data::NotWritable { .. }) => "No permission to write to the data \
                                                              folder. Choose a different one in \
                                                              Settings."
            .to_owned(),
        StartError::DataFolder(Data::NoLinks { path }) => format!(
            "The data folder {} is on a drive that can't make links, such as a \
             FAT or exFAT drive: downloads can't unpack there. Choose another data folder in \
             Settings.",
            shown_path(path, home)
        ),
        StartError::DataFolder(Data::Io { .. }) => {
            "Can't open the data folder. Choose a different one in Settings.".to_owned()
        }
        StartError::DataFolder(Data::Colon { path }) => colon_folder(path, home),
        StartError::ConfigFolder { path, .. } => {
            format!("Can't open the settings folder {}.", shown_path(path, home))
        }
        StartError::ConfigInUse { .. } | StartError::DataInUse { .. } => {
            "Another SixStar window is already open.".to_owned()
        }
        // PLACEHOLDER(copy)
        StartError::SettingsHeld { .. } => {
            "SixStar can't read your settings file. Another program may be using it. SixStar keeps \
             trying."
                .to_owned()
        }
        // W1's line for the slots, which the window shows before it judges anything.
        StartError::GameNotChosen => {
            "Choose the game folder or exe. The other is auto-detected.".to_owned()
        }
        // D14.
        StartError::Unrecorded(_) => "Couldn't save the data folder.".to_owned(),
    }
}

/// J5: the game's files lie inside the data folder.
pub(crate) const GAME_IN_DATA_FOLDER: &str = "The game files are inside SixStar's data folder. \
                                              Move the game somewhere else, or choose a different \
                                              data folder in Settings.";

pub(crate) fn folder_error(error: &FolderError) -> String {
    match error {
        FolderError::NoHome { .. } => {
            "Can't find your home folder. Start SixStar from your desktop's menu.".to_owned()
        }
        FolderError::WindowsVariable { folder, .. } | FolderError::HomeVariable { folder, .. } => {
            let what = if *folder == "config" {
                "settings"
            } else {
                folder
            };
            format!(
                "SixStar can't find its {what} folder. Start it from your \
                 desktop's menu."
            )
        }
    }
}

/// The settings that could not be read and were replaced by the recommended ones.
pub(crate) fn recovered(recovered: &Recovered, home: Option<&Path>) -> String {
    let kept = shown_path(&recovered.kept_as, home);
    match recovered.reason {
        Unreadable::Version(_) => format!(
            "Your settings are from a newer SixStar. Using the recommended ones. Newer file kept \
             as {kept}."
        ),
        Unreadable::Io(_) | Unreadable::Format(_) => format!(
            "Couldn't read your settings. Using the recommended ones. Old file kept as {kept}."
        ),
    }
}

/// A path with the home folder shown as `~` and every character that would leave the line
/// replaced.
fn shown_path(path: &Path, home: Option<&Path>) -> String {
    let shown = match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Some(rest) => format!("~/{}", rest.to_string_lossy()),
        None => path.to_string_lossy().into_owned(),
    };
    shown.replace(char::is_control, "\u{fffd}")
}

/// The line beside Play while the game's folder or exe is not there.
pub(crate) fn game_gone(gone: &Gone, home: Option<&Path>) -> String {
    let (what, path) = match gone {
        Gone::Folder(path) => ("folder", path),
        Gone::Exe(path) => ("exe", path),
    };
    // PLACEHOLDER(copy): the folder's sentence and the exe's
    format!(
        "The game {what} isn't there: {}. Connect its drive or choose it again.",
        shown_path(path, home)
    )
}

/// The saved path Play keeps using when a typed path is refused in its place, by its last name,
/// which loses its middle where the sentence would need a second line under the field for it.
pub(crate) fn still_using(path: &Path) -> String {
    const START: usize = 8;
    const END: usize = 10;
    let name = shown_path(path.file_name().map_or(path, Path::new), None);
    let length = name.chars().count();
    if length <= START + 1 + END {
        return format!("Play still uses {name}.");
    }
    let start: String = name.chars().take(START).collect();
    let end: String = name.chars().skip(length - END).collect();
    format!("Play still uses {start}\u{2026}{end}.")
}

/// Beside Play while an extra folder says why the sandbox would refuse it.
#[cfg(target_os = "linux")]
pub(crate) const EXTRA_FOLDER_TO_FIX: &str = "An extra folder needs fixing in Settings.";

/// Why a folder whose path holds a colon is refused: Proton's container takes its folders as one
/// list split at `:`. Names the path that holds the colon, the target when a link led to it.
fn colon_folder(path: &Path, home: Option<&Path>) -> String {
    format!(
        "{} holds a colon. Choose a different folder.",
        shown_path(path, home)
    )
}

/// Why the sandbox would refuse an extra folder, beside it on the Folders page. `home` and
/// `config` are the folders the sandbox was told to keep from the game.
#[cfg(target_os = "linux")]
pub(crate) fn extra_folder(error: &sandbox::Error, home: &Path, config: &Path) -> String {
    use sandbox::Error;
    let shown = |path: &Path| path.to_string_lossy().into_owned();
    match error {
        Error::NotAFullPath(path) => {
            format!("{} isn't a full path. It must start with /.", shown(path))
        }
        Error::Colon(path) => colon_folder(path, None),
        Error::Missing(path) => format!("{} not found.", shown(path)),
        Error::Unreadable { path, .. } => format!("Can't open {}.", shown(path)),
        // An extra folder may not show the game the backups, even read-only.
        Error::Protected { folder, protected } => {
            let what = if protected == home {
                "your whole home folder"
            } else if protected == config {
                "SixStar's settings"
            } else if protected.ends_with("save-store") || protected.ends_with("game/data") {
                "your saves and backups"
            } else {
                "system files"
            };
            format!(
                "{} would expose {what} to the game. Choose a subfolder.",
                shown(folder)
            )
        }
        Error::Overlap { folder, other } => format!(
            "Writable folder {} overlaps {}. Make it read-only, or choose folders that don't \
             overlap.",
            shown(folder),
            shown(other)
        ),
        // The check of the extra folders gives none of these.
        Error::BubblewrapMissing
        | Error::NamespacesForbidden { .. }
        | Error::Variable(_)
        | Error::NoWaylandSocket(_)
        | Error::OutputIsATerminal
        | Error::Unwatched
        | Error::Node(_)
        | Error::Setup { .. }
        | Error::Start(_) => FAULT.to_owned(),
    }
}

/// Why an installed Proton cannot be picked, beside it on the Proton page; `name` is its folder's.
/// `None` where no sentence says it.
#[cfg(target_os = "linux")]
pub(crate) fn refused_proton(error: &SetupError, name: &str) -> Option<String> {
    match error {
        SetupError::OtherRuntime { .. } => Some(format!(
            "GE-Proton {} needs an unsupported older runtime. Pick GE-Proton 11 or newer.",
            name.strip_prefix("GE-Proton").unwrap_or(name)
        )),
        SetupError::ProtonGone { .. } => Some(format!("{name} not found. Pick another version.")),
        SetupError::Colon { path } => Some(proton_colon(path)),
        SetupError::Mods(_)
        | SetupError::Cancelled
        | SetupError::NoPython { .. }
        | SetupError::Offline { .. }
        | SetupError::Fetch { .. }
        | SetupError::ProtonFailed { .. }
        | SetupError::Incomplete { .. }
        | SetupError::Sandbox(_)
        | SetupError::NotUnicode { .. }
        | SetupError::DiskFull { .. }
        | SetupError::File { .. } => None,
    }
}

/// Why a Proton whose path holds a colon cannot be used; names the path that holds it.
#[cfg(target_os = "linux")]
pub(crate) fn proton_colon(path: &Path) -> String {
    format!(
        "{} holds a colon. Move it, or pick another Proton.",
        shown_path(path, None)
    )
}

/// A variable the table of settings does not take, beside the field it was typed into.
pub(crate) fn refused_variable(name: &str) -> String {
    crate::engine::list::refused_variable(name)
}

/// R15: a start beside a game of the same data folder.
pub(crate) const ALREADY_RUNNING: &str = "The game is already running. Stop it first.";
/// D9: the window opened while a start from outside it runs the game: from another window, Steam,
/// Lutris or a terminal.
pub(crate) const RUNNING_ELSEWHERE: &str =
    "The game was started outside this window. Close the game first.";
/// B12: the desktop gave the game's window the plain connection.
#[cfg(target_os = "linux")]
pub(crate) const PLAIN_WINDOW: &str = "Your desktop can't restrict the game's window, so the \
                                       game can read the clipboard or record the screen.";
/// A5.
#[cfg(target_os = "linux")]
pub(crate) const NO_SPEAKERS: &str = "Game sound can't reach your speakers.";
/// A6.
#[cfg(target_os = "linux")]
pub(crate) const NO_MICROPHONE: &str = "Can't open your microphone, so the game can't hear you.";
/// G21: the reset of the Windows folder makes it anew.
#[cfg(target_os = "linux")]
pub(crate) const WINDOWS_FOLDER: &str = "Setting up the game's Windows folder.";
/// A start refused while Wine's settings window is open.
#[cfg(target_os = "linux")]
pub(crate) const WINECFG_OPEN: &str = "winecfg is open. Close it to play.";

/// The window's name of a part of the Windows setup with its version, as the Getting ready list
/// names it. The chosen build's step takes its name from the list: [`build_step`].
#[cfg(windows)]
pub(crate) fn part_name(part: setup::Part, version: &str) -> String {
    match part {
        setup::Part::Larp => format!("larp {version}"),
        _ => part_label(part).to_owned(),
    }
}

/// The window's name of a part of the Windows setup without its version.
#[cfg(windows)]
fn part_label(part: setup::Part) -> &'static str {
    match part {
        setup::Part::Larp => "larp",
        // For a build whose name nobody knows.
        setup::Part::Build => "Build",
        setup::Part::ControllerSupport => "Controller support",
        // PLACEHOLDER(copy)
        setup::Part::Direct3d => "Direct3D",
    }
}

/// The window's name of a part of the setup with its version, as the Getting ready list names it.
/// The chosen build's step takes its name from the list: [`build_step`].
#[cfg(target_os = "linux")]
pub(crate) fn part_name(part: setup::Part, version: &str) -> String {
    use setup::Part;
    match part {
        Part::Larp => format!("larp {version}"),
        Part::Proton => format!("Proton {version}"),
        Part::Umu => format!("umu {version}"),
        Part::Build
        | Part::ControllerSupport
        | Part::ShaderCompiler
        | Part::ProtonRuntime
        | Part::WindowsFolder => part_label(part).to_owned(),
    }
}

/// The window's name of a part of the setup without its version.
#[cfg(target_os = "linux")]
fn part_label(part: setup::Part) -> &'static str {
    use setup::Part;
    match part {
        Part::Larp => "larp",
        // For a build whose name nobody knows.
        Part::Build => "Build",
        Part::Proton => "Proton",
        Part::Umu => "umu",
        Part::ControllerSupport => "Controller support",
        Part::ShaderCompiler => "Shader compiler",
        Part::ProtonRuntime => "Proton runtime",
        Part::WindowsFolder => "Windows folder",
    }
}

/// The Getting ready list's step of the build that starts in larp's place: its name as the signed
/// list words it, and its installed version.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn build_step(name: &str, version: &str) -> String {
    match (name.is_empty(), version.is_empty()) {
        (true, _) => part_label(setup::Part::Build).to_owned(),
        (false, true) => name.to_owned(),
        (false, false) => format!("{name} {version}"),
    }
}

/// The name of larp's official release on its card, beside the builds the signed list names.
pub(crate) const OFFICIAL_BUILD: &str = "larp (official)";
/// A build's state without a version.
pub(crate) const NOT_INSTALLED: &str = "Not installed";

/// A build's version and whether it is on the computer.
pub(crate) fn build_state(version: Option<&str>, installed: bool) -> String {
    let state = if installed {
        "Installed"
    } else {
        NOT_INSTALLED
    };
    match version {
        Some(version) => format!("{version} · {state}"),
        None if installed => state.to_owned(),
        None => NOT_INSTALLED.to_owned(),
    }
}

/// What there is to know about the offer for an installed build, and whether it is calm: nothing
/// is wrong with the build.
pub(crate) fn build_offer_note(offer: &BuildOffer) -> (&'static str, bool) {
    if offer.repair {
        (FILES_DAMAGED, false)
    } else if offer.changed {
        (FILE_CHANGED, false)
    } else {
        ("Shaders compile again (10-30 min).", true)
    }
}

/// What the main act of a build's card does. Each of them downloads the build.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BuildAct {
    Install,
    Update,
    /// The version it has, once more, because its files are missing or changed.
    Repair,
}

/// The word of a build's main act with the size it downloads, when its size is known.
pub(crate) fn build_install(act: BuildAct, size: Option<u64>) -> String {
    let word = match act {
        BuildAct::Install => "INSTALL",
        BuildAct::Update => "UPDATE",
        BuildAct::Repair => "REPAIR",
    };
    match size {
        Some(size) => format!("{word} {}", size_of_download(size)),
        None => word.to_owned(),
    }
}

/// What a screen reader calls the main act of the build `name`.
pub(crate) fn build_install_name(act: BuildAct, name: &str) -> String {
    match act {
        BuildAct::Install => format!("Install {name}"),
        BuildAct::Update => format!("Update {name}"),
        BuildAct::Repair => format!("Repair {name}"),
    }
}

/// Why no browser opened for the build request, and the site where a person opens one by hand.
pub(crate) fn request_failed(site: Site) -> String {
    format!("Couldn't open the browser. Go to {}.", site.page())
}

/// Why no browser opened for the Save Garage link, and the page where a person opens one by hand.
pub(crate) fn save_garage_failed() -> String {
    format!(
        "Couldn't open the browser. Go to {}.",
        SAVE_GARAGE_URL.trim_start_matches("https://")
    )
}

/// The name of a Sources page row: a download part or the list hosts.
pub(crate) fn source_part_name(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::Larp => "larp (official)",
        SourceKind::Proton => "Proton",
        SourceKind::Umu => "umu",
        SourceKind::Runtime => "umu's runtime",
        SourceKind::Sdl3 => "SDL3.dll",
        SourceKind::D3dCompiler => "d3dcompiler_47.dll",
        SourceKind::Hosts => "Update hosts",
    }
}

/// An own build whose repository is not known any more, on the saves page and in the run's steps.
pub(crate) const LARP_YOUR_REPOSITORY: &str = "larp (your repository)";

/// Why the Builds page refuses a repository link before anything is asked.
pub(crate) fn larp_link_refused() -> String {
    "That isn't a repository link. Use one like https://host/owner/name.".to_owned()
}

/// Why the Sources page refuses an address or a host beside its field.
pub(crate) fn source_refused(error: &SourceError) -> String {
    match error {
        SourceError::Address(_) => {
            "That isn't a web address. Use one that starts with https://.".to_owned()
        }
        SourceError::Host(_) => {
            "That isn't an update host. Use an https:// address that ends in /.".to_owned()
        }
        SourceError::Repository(_) => larp_link_refused(),
    }
}

/// The person cancelled a download of an own build. Its card says beside this what is installed,
/// and whether files of it are missing.
pub(crate) const LARP_DOWNLOAD_CANCELLED: &str = "Download cancelled.";

/// Why the window's Play or a tool could not choose the files of a start.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn start_files_error(error: &BuildsStartError, maker: Option<Maker>) -> String {
    match error {
        BuildsStartError::Files(error) => files_error(error, maker),
    }
}

/// The title of the question before an own build is added: `Add <name>?`.
pub(crate) fn add_build_title(name: &str) -> String {
    format!("Add {name}?")
}

/// The text of the question before an own build is added, naming the repository without its
/// scheme; `inside_sandbox` is whether a sandbox holds the game on this computer now.
pub(crate) fn add_build_warning(repository: &str, inside_sandbox: bool) -> String {
    let name = crate::engine::builds::repository_name(repository);
    let runs = if inside_sandbox {
        "They run inside the sandbox."
    } else {
        "No sandbox holds it: it can read and change all your files."
    };
    format!("{name} isn't on SixStar's list, and nobody checked its files. {runs}")
}

/// The heading of an own build's file list: `Which file?`, or `Which file of <version>?` when the
/// rule matched no file or two in a newer release.
pub(crate) fn file_choice_title(version: Option<&str>) -> String {
    match version {
        Some(version) => format!("Which file of {version}?"),
        None => "Which file?".to_owned(),
    }
}

/// The title of the question before an own build's card and files are removed; `label` is its
/// one-line form.
pub(crate) fn own_remove_title(label: &str) -> String {
    format!("Remove {label}?")
}

/// The text of that question: its files go too when anything was downloaded, and while it is the
/// played build the official larp plays from then on.
pub(crate) fn own_remove_text(has_files: bool, played: bool) -> String {
    let mut text = if has_files {
        "Its files and its card go. Your saves stay.".to_owned()
    } else {
        "Its card goes.".to_owned()
    };
    if played {
        text.push_str(" The official larp plays from then on.");
    }
    text
}

/// The sentence of a release without a stable release, on an own build's card.
pub(crate) const NO_FINISHED_RELEASE: &str = "No finished release yet.";

/// What a build's install or removal is doing, under its card.
pub(crate) fn build_work(work: BuildWork) -> String {
    build_work_of(work, None)
}

/// [`build_work`] with the bytes the download takes once SixStar knows them: the size stands in
/// the progress line as soon as it is known.
pub(crate) fn build_work_of(work: BuildWork, size: Option<u64>) -> String {
    match work {
        // The card's spinner says it.
        BuildWork::LookingUp => String::new(),
        BuildWork::Installing(Progress::Active { done, total }) if total > 0 => match size {
            Some(size) => format!(
                "Downloading: {}% of {}",
                share_percent(done, total),
                size_of_download(size)
            ),
            None => format!("Downloading: {}%", share_percent(done, total)),
        },
        BuildWork::Installing(Progress::Active { done, .. } | Progress::Reconnecting { done }) => {
            format!("Downloading: {}", amount(done))
        }
        BuildWork::Installing(Progress::Checking) => "Checking…".to_owned(),
        BuildWork::Installing(Progress::Unpacking | Progress::Preparing | Progress::Done) => {
            "Unpacking…".to_owned()
        }
        BuildWork::Starting | BuildWork::Installing(Progress::Waiting) => match size {
            Some(size) => format!("Downloading: {}", size_of_download(size)),
            None => "Starting the download…".to_owned(),
        },
        BuildWork::Removing => "Removing…".to_owned(),
    }
}

/// The size a download takes: never less than it is.
fn size_of_download(bytes: u64) -> String {
    size(bytes, Round::Up)
}

/// Why builds can't be installed, updated, removed or checked while the game runs.
#[cfg(any(target_os = "linux", windows))]
pub(crate) const BUILDS_WHILE_PLAYING: &str = "Builds can't change while the game is running.";
/// The same while Play gets the game ready, or a reset or winecfg runs.
#[cfg(any(target_os = "linux", windows))]
pub(crate) const BUILDS_WHILE_SETTING_UP: &str =
    "Builds can't change while the game is getting ready.";
/// Beside Play while a build is installed or removed.
#[cfg(any(target_os = "linux", windows))]
pub(crate) const BUILD_WORK_UNDERWAY: &str = "A build is being installed or removed.";
/// On the card of the chosen build that no signed list names any more and that is not installed.
#[cfg(any(target_os = "linux", windows))]
pub(crate) const BUILD_NOT_LISTED: &str = "This build is no longer offered. Pick another one.";

/// On the card of the chosen build that the signed list keeps for other graphics cards.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn build_for_other_cards(cards: &OtherCards) -> String {
    match cards {
        OtherCards::Of(makers) => format!(
            "This build needs {}. Pick another one.",
            card_of_any(makers)
        ),
        OtherCards::NotOf(maker) => format!(
            "This build isn't for {} cards. Pick another one.",
            listed_maker(*maker)
        ),
    }
}

/// Why a build the list names is not for this computer, under its line on a gray card: the
/// system's sentence first, and the card's after it when both do not fit.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn build_reason(fit: &crate::engine::builds::Fit) -> String {
    use crate::engine::builds::Fit;
    match fit {
        Fit::Fits => String::new(),
        Fit::OtherSystems { systems, cards } => {
            let system = format!("Made for {}.", listed_systems(systems));
            match cards {
                Some(cards) => format!("{system} {}", card_reason(cards)),
                None => system,
            }
        }
        Fit::OtherCards(cards) => card_reason(cards),
    }
}

/// "Made for AMD cards.", "Made for AMD and Intel cards."; for `not_makers` "Not made for NVIDIA
/// cards.", which names this computer's maker alone.
#[cfg(any(target_os = "linux", windows))]
fn card_reason(cards: &OtherCards) -> String {
    match cards {
        OtherCards::Of(makers) => format!("Made for {} cards.", listed_makers(makers)),
        OtherCards::NotOf(maker) => format!("Not made for {} cards.", listed_maker(*maker)),
    }
}

/// What the chosen build's gray card says in place of the reason: the sentence of 2026-12-22 for a
/// card, and that the build is made for the system for a system. When both do not fit, the
/// system's sentence stands alone.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn build_chosen_reason(fit: &crate::engine::builds::Fit) -> String {
    use crate::engine::builds::Fit;
    match fit {
        Fit::Fits => String::new(),
        Fit::OtherSystems { systems, .. } => format!(
            "This build is made for {}. Pick another one.",
            listed_systems(systems)
        ),
        Fit::OtherCards(cards) => build_for_other_cards(cards),
    }
}

/// The systems a build is made for, in the entry's order: "Linux", "Linux and macOS", or "Linux,
/// Windows and macOS".
#[cfg(any(target_os = "linux", windows))]
fn listed_systems(systems: &[System]) -> String {
    let names: Vec<&str> = systems
        .iter()
        .map(|&system| listed_system(system))
        .collect();
    join_names(&names)
}

/// A system as the list's sentences name it.
#[cfg(any(target_os = "linux", windows))]
fn listed_system(system: System) -> &'static str {
    match system {
        System::Linux => "Linux",
        System::Windows => "Windows",
        System::MacOs => "macOS",
    }
}

/// The makers a build is made for, in the entry's order: "AMD", "AMD and Intel", or "AMD, NVIDIA
/// and Intel".
#[cfg(any(target_os = "linux", windows))]
fn listed_makers(makers: &[CardMaker]) -> String {
    let names: Vec<&str> = makers.iter().map(|&maker| listed_maker(maker)).collect();
    join_names(&names)
}

/// Names in their own order as one phrase: "A", "A and B", "A, B and C".
#[cfg(any(target_os = "linux", windows))]
fn join_names(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// "an AMD card", or "an AMD, NVIDIA or Intel card": every name here takes "an".
#[cfg(any(target_os = "linux", windows))]
fn card_of_any(makers: &[CardMaker]) -> String {
    let names: Vec<_> = makers.iter().map(|&maker| listed_maker(maker)).collect();
    match names.split_last() {
        Some((last, before)) if !before.is_empty() => {
            format!("an {} or {last} card", before.join(", "))
        }
        _ => format!("an {} card", names.concat()),
    }
}

#[cfg(any(target_os = "linux", windows))]
fn listed_maker(maker: CardMaker) -> &'static str {
    match maker {
        CardMaker::Amd => maker_name(Maker::Amd),
        CardMaker::Nvidia => maker_name(Maker::Nvidia),
        CardMaker::Intel => maker_name(Maker::Intel),
        CardMaker::Apple => "Apple",
    }
}

/// A build's look-up, install or removal failed for a reason the person can do nothing about.
#[cfg(any(target_os = "linux", windows))]
pub(crate) const BUILD_FAULT: &str =
    "A build step failed. Open Logs, and send the report from there.";

/// Play refused: the chosen build is not installed, or its files are gone.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn build_not_installed(name: &str) -> String {
    format!("{name} isn't installed. Install it on the Builds page, or pick another build.")
}

/// On the card of a build or a mod that the list calls malware.
// PLACEHOLDER(copy)
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn blocked(text: &str) -> String {
    format!("Blocked: {text}")
}

/// What the list says of a build or a mod, then why its last change failed, when it did.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn with_problem(said: String, problem: Option<String>) -> String {
    match problem {
        Some(problem) => format!("{said} {problem}"),
        None => said,
    }
}

/// Play refused: the list calls the chosen build malware.
// PLACEHOLDER(copy)
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn build_blocked(name: &str, text: &str) -> String {
    format!("{} is blocked: {text}", printable(name))
}

/// Play refused: the chosen build is not installed, and no list names it any more.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn build_no_longer_offered(name: &str) -> String {
    format!(
        "{} is no longer offered. Pick another build.",
        printable(name)
    )
}

/// Why the safety backup before a start failed: the backups folder it writes into is named so
/// the person can check that one.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn backup_failed(folder: &Path, home: Option<&Path>) -> String {
    format!(
        "Couldn't write the backup to {}. Check the folder permissions.",
        shown_path(folder, home)
    )
}

/// The host of an address, for a sentence that names where a download comes from.
fn host_of(address: &str) -> Option<String> {
    let address = reqwest::Url::parse(address).ok()?;
    address.host_str().map(str::to_owned)
}

/// Whether a maker's host answered with a status that refuses this computer, not a passing
/// failure.
fn refuses_this_computer(status: u16) -> bool {
    matches!(status, 403 | 410 | 451)
}

/// Why the look-up of the own build `name` found nothing to offer, under its card: no finished
/// release yet, a private address refused, or the sentence every build's card gives.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn own_lookup_error(error: &LookupError, name: &str) -> String {
    match error {
        LookupError::NoRelease { .. } => NO_FINISHED_RELEASE.to_owned(),
        LookupError::PrivateNetwork { address } => host_of(address).map_or_else(
            || {
                format!(
                    "{name} names this computer or a private network. Use a public repository link."
                )
            },
            |host| {
                format!(
                    "{host} names this computer or a private network. Use a public repository link."
                )
            },
        ),
        _ => lookup_error(error, name),
    }
}

/// Why the look-up of the build `name` found nothing to offer, under its card. A release refused
/// for its downloads names itself and its build as the engine read them.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn lookup_error(error: &LookupError, name: &str) -> String {
    let from = |address: &str, sentence: fn(&str) -> String| {
        host_of(address).map_or_else(|| BUILD_FAULT.to_owned(), |host| sentence(&host))
    };
    match error {
        LookupError::NoArchive { build, version, .. } => {
            format!("{build} {version} has no download to install.")
        }
        LookupError::SeveralArchives { build, version, .. } => format!(
            "{build} {version} has more than one download, and none is marked as the one to \
             install."
        ),
        LookupError::NoConnection { address, .. } => from(address, |host| {
            format!("{host} is unreachable. Check your network.")
        }),
        LookupError::Status { address, status } => host_of(address).map_or_else(
            || BUILD_FAULT.to_owned(),
            |host| {
                if *status == 404 {
                    format!("{host} has no such repository.")
                } else if refuses_this_computer(*status) {
                    format!("{host} refuses this computer (HTTP {status}). Pick another build.")
                } else {
                    format!("{host} didn't answer properly. Try again later.")
                }
            },
        ),
        LookupError::Slow { address, .. } => from(address, |host| {
            format!("{host} didn't answer properly. Try again later.")
        }),
        LookupError::Unreadable {
            address, refused, ..
        } => {
            if *refused {
                from(address, |host| {
                    format!(
                        "{host}'s release list was refused. Try again later or pick another build."
                    )
                })
            } else {
                from(address, |host| {
                    format!("{host} didn't answer properly. Try again later.")
                })
            }
        }
        LookupError::NoRelease { .. } => format!("{name} has no release to install yet."),
        LookupError::Cancelled
        | LookupError::Repository { .. }
        | LookupError::PrivateNetwork { .. }
        | LookupError::BadVersion { .. } => BUILD_FAULT.to_owned(),
    }
}

/// Why the install of the build `name` failed, under its card; the version before stays.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn install_error(error: &InstallError, name: &str) -> String {
    let full =
        || format!("The drive filled up while getting {name}. Free some space, then try again.");
    match error {
        InstallError::Busy => BUILD_BUSY.to_owned(),
        InstallError::Fetch {
            version, source, ..
        } => match source.as_ref() {
            FetchError::NoConnection { detail, .. }
                if detail.contains(crate::engine::fetch::PRIVATE_NETWORK) =>
            {
                format!("The download address of {name} names this computer or a private network.")
            }
            FetchError::NoConnection { address, .. } => host_of(address).map_or_else(
                || BUILD_FAULT.to_owned(),
                |host| format!("{host} is unreachable. Check your network."),
            ),
            FetchError::Cut { .. } => {
                format!("The download of {name} broke off. Install it again to go on.")
            }
            FetchError::Status { address, status } => host_of(address).map_or_else(
                || BUILD_FAULT.to_owned(),
                |host| {
                    if refuses_this_computer(*status) {
                        format!("{host} refuses this computer (HTTP {status}). Pick another build.")
                    } else {
                        format!("{host} won't send {name} right now. Try again later.")
                    }
                },
            ),
            FetchError::NoSpace { missing, .. } => format!(
                "{name} needs {} more space. Free some space, then try again.",
                size_of_download(*missing)
            ),
            FetchError::DiskFull { .. } => full(),
            FetchError::File { source, .. }
                if matches!(
                    source.kind(),
                    std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded
                ) =>
            {
                full()
            }
            FetchError::InUse { .. } => build_in_use(name),
            FetchError::Archive { .. } => format!("{name} {version} can't be unpacked."),
            FetchError::NotHttps { .. } => {
                format!("The download address of {name} is not a public HTTPS address.")
            }
            FetchError::File { .. } => DATA_FOLDER_UNWRITABLE.to_owned(),
            FetchError::Cancelled
            | FetchError::Busy { .. }
            | FetchError::WrongSize { .. }
            | FetchError::WrongSha256 { .. }
            | FetchError::BadName { .. }
            | FetchError::NoAddress { .. } => BUILD_FAULT.to_owned(),
        },
        InstallError::NoExecutable {
            version,
            executable,
            ..
        } => format!("{name} {version} has no {executable}."),
        InstallError::TwoExecutables {
            version,
            executable,
            ..
        } => format!("{name} {version} holds {executable} twice."),
        InstallError::NoProgram { file } => {
            format!("No program for Windows is in {file}.")
        }
        InstallError::DiskFull { .. } => full(),
        InstallError::InUse { .. } => build_in_use(name),
        InstallError::File { source, .. }
            if matches!(
                source.kind(),
                std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded
            ) =>
        {
            full()
        }
        InstallError::File { .. } => DATA_FOLDER_UNWRITABLE.to_owned(),
        #[cfg(target_os = "linux")]
        InstallError::Tools(error) => mod_error(error),
        InstallError::Cancelled
        | InstallError::BadId { .. }
        | InstallError::Source { .. }
        | InstallError::NoPending { .. } => BUILD_FAULT.to_owned(),
    }
}

/// Why the removal of the build `name` failed, under its card.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn remove_error(error: &InstallError, name: &str) -> String {
    match error {
        InstallError::Busy => BUILD_BUSY.to_owned(),
        InstallError::InUse { .. } => build_in_use(name),
        InstallError::DiskFull { .. } | InstallError::File { .. } => {
            format!("{name} couldn't be removed completely. Try again.")
        }
        #[cfg(target_os = "linux")]
        InstallError::Tools(error) => mod_error(error),
        InstallError::Cancelled
        | InstallError::BadId { .. }
        | InstallError::Source { .. }
        | InstallError::Fetch { .. }
        | InstallError::NoExecutable { .. }
        | InstallError::TwoExecutables { .. }
        | InstallError::NoProgram { .. }
        | InstallError::NoPending { .. } => BUILD_FAULT.to_owned(),
    }
}

/// A file of the build `name` stayed open in another program past the wait.
#[cfg(any(target_os = "linux", windows))]
fn build_in_use(name: &str) -> String {
    format!(
        "{name} couldn't be changed because a file is still in use. Close what's using it, then try again."
    )
}

/// Another install or removal of a build holds the data folder.
#[cfg(any(target_os = "linux", windows))]
pub(crate) const BUILD_BUSY: &str =
    "Another build is being installed or removed. Try again once it's done.";
/// Why a build cannot be installed, removed or looked at while Storage clears the data folder.
#[cfg(any(target_os = "linux", windows))]
pub(crate) const BUILDS_WHILE_CLEARING: &str = "Builds wait while files are cleared.";

/// Under Play's bar while something is downloaded: the time until the game shows, as one sum so
/// that no two times stand beside each other. `downloads` is what is left of them at the rate seen.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn time_to_game(downloads: Option<std::time::Duration>) -> String {
    match downloads {
        Some(left) => format!(
            "~{} min to download, then 10 to 30 min for shaders.",
            left.as_secs().div_ceil(60).max(1)
        ),
        None => "Then 10 to 30 min for shaders.".to_owned(),
    }
}

/// The same where no wait for shaders is known to follow; nothing until the rate says the minutes.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn time_to_files(downloads: Option<std::time::Duration>) -> Option<String> {
    let minutes = downloads?.as_secs().div_ceil(60).max(1);
    Some(format!("~{minutes} min to download."))
}

/// Under Play's bar once nothing is left to download and the first start still compiles shaders.
pub(crate) const SHADERS_TIME: &str = "10 to 30 min for shaders.";

/// Before the first Play: what the click starts, the downloads by the signed list and the shaders
/// after them; `download` is the bytes still to download.
pub(crate) fn first_start(download: u64) -> String {
    match download {
        0 => "First start: 10 to 30 minutes.".to_owned(),
        bytes => format!(
            "First start: {}, then 10 to 30 minutes.",
            size_of_download(bytes)
        ),
    }
}

/// Under Play's bar while every shader compiles, before anybody has played.
#[cfg(any(target_os = "linux", windows))]
pub(crate) const FIRST_START: &str = "The first start takes 10 to 30 minutes.";

/// The same once a new version makes shaders compile again; `None` where none do.
pub(crate) fn shaders_again(shaders: Recompile) -> Option<&'static str> {
    match shaders {
        Recompile::Full => Some(ALL_SHADERS_AGAIN),
        Recompile::Partial => Some(SOME_SHADERS_AGAIN),
        Recompile::None => None,
    }
}

/// Under Play's bar, as "312 of 760 MB": the bytes that are there, in the unit of all of them.
pub(crate) fn amount_of(done: u64, total: u64) -> String {
    let whole = size(total, Round::Up);
    let (Some((_, unit)), Some((part, part_unit))) = (
        whole.split_once(NO_BREAK_SPACE),
        amount(done.min(total))
            .split_once(NO_BREAK_SPACE)
            .map(|(part, unit)| (part.to_owned(), unit.to_owned())),
    ) else {
        return whole;
    };
    if part_unit == unit {
        format!("{part} of {whole}")
    } else {
        format!("{part}{NO_BREAK_SPACE}{part_unit} of {whole}")
    }
}

/// A count with its thousands set apart: "12,480".
pub(crate) fn count(number: u64) -> String {
    let digits = number.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

/// How long the running game has run, at the end of Play's bar: "4:07", "1:02:14".
pub(crate) fn running_for(seconds: u64) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// R18: the Windows folder was made anew, and these were kept.
#[cfg(target_os = "linux")]
pub(crate) fn reset_done(kept: &[setup::Kept]) -> String {
    use setup::Kept;
    let mut names: Vec<&str> = Vec::new();
    for kept in kept {
        let name = match kept {
            Kept::Saves => "saves",
            Kept::GameSettings => "game settings",
            Kept::ShaderCaches => "shader caches",
        };
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let kept = match names.split_last() {
        Some((last, [])) => (*last).to_owned(),
        Some((last, before)) => format!("{} and {last}", before.join(", ")),
        None => "nothing".to_owned(),
    };
    format!("Windows folder reset. Kept: {kept}.")
}

/// R21, for each switch the start could not give the game.
#[cfg(target_os = "linux")]
pub(crate) fn withheld(switch: launch::Switch) -> String {
    let what = match switch {
        launch::Switch::Network => "the network",
    };
    format!("Can't give the game {what} in this version yet.")
}

/// What the window knows when it puts a failed start into words.
#[cfg(any(target_os = "linux", windows))]
pub(crate) struct Known<'a> {
    pub(crate) home: Option<&'a Path>,
    pub(crate) data_folder: &'a Path,
    /// The extra folders, whose refusal the Folders page explains.
    #[cfg(target_os = "linux")]
    pub(crate) extra: &'a [std::path::PathBuf],
    /// The system check's last answer, which knows package names and the namespace rule.
    #[cfg(target_os = "linux")]
    pub(crate) report: Option<&'a hardware::Report>,
}

/// No host answered before the first byte of what this start still needs, the first one or not.
#[cfg(any(target_os = "linux", windows))]
fn offline(missing: u64) -> String {
    format!(
        "You're offline. The game needs a {} download first.",
        size(missing, Round::Up)
    )
}

/// The sentence for a Windows setup that did not finish. A part
/// missing from a package whose size and SHA-256 matched the signed list is the list's fault, as
/// on Linux.
#[cfg(windows)]
pub(crate) fn setup_error(error: &SetupError) -> String {
    match error {
        SetupError::Cancelled => STOPPED.to_owned(),
        SetupError::Busy => "Couldn't get the game ready: another operation is using the data \
                             folder. Try again when it finishes."
            .to_owned(),
        SetupError::Offline { missing, .. } => offline(*missing),
        SetupError::Fetch {
            part,
            version,
            source,
        } => fetch_error(*part, version, source),
        SetupError::InUse { path } => crate::engine::mods::in_use(path),
        SetupError::Mods(error) => mod_error(error),
        SetupError::TooLong(error) => error.to_string(),
        SetupError::Incomplete { .. } | SetupError::DiskFull { .. } | SetupError::File { .. } => {
            FAULT.to_owned()
        }
    }
}

/// A file of the setup stayed open in another program past the wait.
#[cfg(target_os = "linux")]
fn setup_in_use() -> String {
    "A file is still in use. Close what's using it, then try again.".to_owned()
}

/// The sentence for a setup that did not finish: G7 to G20, P1, R19, B1 to B11, and X1 for the
/// rare rest.
#[cfg(target_os = "linux")]
pub(crate) fn setup_error(error: &SetupError, known: &Known<'_>) -> String {
    match error {
        // Nothing was chosen on the way to a start, as `mod_error` would say.
        SetupError::Mods(crate::engine::mods::Error::Changed) => {
            "The mod files changed just now. Press Play again.".to_owned()
        }
        SetupError::Mods(error) => mod_error(error),
        SetupError::Cancelled => STOPPED.to_owned(),
        SetupError::Offline { missing, .. } => offline(*missing),
        SetupError::Fetch {
            part,
            version,
            source,
        } => fetch_error(*part, version, source),
        SetupError::ProtonGone { path }
        | SetupError::OtherRuntime { proton: path, .. }
        | SetupError::Colon { path } => refused_proton(
            error,
            &path
                .file_name()
                .map_or_else(|| path.to_string_lossy(), |name| name.to_string_lossy()),
        )
        .unwrap_or_else(|| FAULT.to_owned()),
        SetupError::ProtonFailed { .. } => "Proton didn't start. Open Logs to see why, or pick a \
                                            different Proton in Settings."
            .to_owned(),
        SetupError::Sandbox(error) => sandbox_error(error, known),
        SetupError::NoPython { .. }
        | SetupError::Incomplete { .. }
        | SetupError::NotUnicode { .. }
        | SetupError::DiskFull { .. }
        | SetupError::File { .. } => FAULT.to_owned(),
    }
}

/// The save set every build plays that has none of its own.
pub(crate) const SHARED_SAVES: &str = "Shared saves";
/// The empty place under SAVE SETS: one sentence, split around the link word.
pub(crate) const SAVES_FROM_CONSOLE: &str =
    "From a console: export a PC port save in Save Garage, then import it here.";
/// The sentence before the link to Save Garage.
pub(crate) const SAVES_FROM_CONSOLE_BEFORE: &str = "From a console: export a PC port save in ";
/// The link word of that sentence.
pub(crate) const SAVE_GARAGE: &str = "Save Garage";
/// The sentence after the link to Save Garage.
pub(crate) const SAVES_FROM_CONSOLE_AFTER: &str = ", then import it here.";
/// Where the link word opens.
pub(crate) const SAVE_GARAGE_URL: &str = "https://github.com/NotHGM/save-garage";
/// A backup worked.
pub(crate) const SAVES_BACKED_UP: &str = "Saves backed up.";
/// A restore worked.
pub(crate) const SAVES_RESTORED: &str = "Saves restored.";
/// A save set took the place of the saves in use.
pub(crate) const SAVES_USED: &str = "Save set in use.";

/// Whether the sentence on Saves says that an act worked.
pub(crate) fn is_saves_done(sentence: &str) -> bool {
    matches!(sentence, SAVES_BACKED_UP | SAVES_RESTORED | SAVES_USED)
}

/// Where a mod comes from, on its badge: a mod SixStar's list names.
pub(crate) const MOD_CURATED: &str = "Curated";
/// One the person added.
#[cfg(any(target_os = "linux", windows))]
pub(crate) const MOD_LOCAL: &str = "Local";
/// One the list named when it was installed, and names no longer.
pub(crate) const MOD_DELISTED: &str = "Previously listed";
/// The heading a listed mod stands under when the list names none.
pub(crate) const MOD_OTHER: &str = "Other";

/// How larp says how many code files of its own it loads from another folder.
pub(crate) fn other_mods(count: usize) -> String {
    if count == 1 {
        "larp also loads 1 mod from another folder.".to_owned()
    } else {
        format!("larp also loads {count} mods from another folder.")
    }
}

/// The sentence for a mod path typed without the full path it needs, on Linux.
#[cfg(target_os = "linux")]
pub(crate) const MOD_FULL_PATH: &str = "The mod path needs a full path, starting with /.";

/// The sentence for a mod path typed without the full path it needs, on Windows.
#[cfg(windows)]
pub(crate) const MOD_FULL_PATH: &str =
    "The mod path needs a full path, starting with a drive such as C:\\.";

/// The sentence for a typed mod file that is not there.
#[cfg(any(target_os = "linux", windows))]
pub(crate) const MOD_FILE_MISSING: &str = "File not found.";

/// The sentence for a typed mod folder that is not there.
#[cfg(any(target_os = "linux", windows))]
pub(crate) const MOD_FOLDER_MISSING: &str = "Folder not found.";

/// The sentence for a mod path of the other kind than the choice asked for.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn mod_wrong_kind(folder: bool) -> String {
    if folder {
        "Choose a folder with a .dll or .asi file inside, not a file.".to_owned()
    } else {
        "Choose a .dll or .asi file, not a folder.".to_owned()
    }
}

/// The store's folder as a sentence names it, from the data folder on.
#[cfg(target_os = "linux")]
const MOD_STORE: &str = "tools/.mods";

/// The store's folder as a sentence names it, from the data folder on, with single backslashes.
#[cfg(windows)]
const MOD_STORE: &str = r"tools\.mods-windows";

/// Follows a sentence about a mod file or a helper that is gone on Windows, which an antivirus
/// scanner most often removed. Empty on Linux.
#[cfg(any(target_os = "linux", windows))]
const ANTIVIRUS: &str = if cfg!(windows) {
    " Your antivirus may have removed it."
} else {
    ""
};

/// Why a mod was refused, on the card of the mod that caused it.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn mod_error(error: &crate::engine::mods::Error) -> String {
    use crate::engine::mods::Error;
    match error {
        Error::Busy => "The game or another mod change is still running.",
        Error::GameState(_) => {
            "Can't check whether the game is running. Check access to the data folder."
        }
        Error::Changed => "The selection changed. Choose the mod again.",
        Error::Installed => "This mod is already installed.",
        Error::Conflict => "Turn off the conflicting mod first.",
        Error::BuildConflict(name) => {
            return format!("The build already uses {name:?}. Turn off the conflicting mod.");
        }
        Error::NoLibrary => "Choose a .dll or .asi file or a folder with one at the top level.",
        Error::Path => {
            "Choose regular files without links, hidden characters or conflicting names."
        }
        Error::Limit => "This mod exceeds the size or file limit. Choose a smaller package.",
        Error::Package | Error::Download(FetchError::Archive { .. }) => {
            "The mod package is incomplete or unsafe. Try another copy."
        }
        Error::Store => {
            return format!(
                "Your list of mods is damaged. Delete the folder {MOD_STORE} in your data folder \
                 to play without mods, then add them again."
            );
        }
        Error::Newer => {
            return format!(
                "Your mods were last changed by a newer SixStar. Update this one, or delete the \
                 folder {MOD_STORE} in your data folder to play without mods."
            );
        }
        Error::Stray(path) => {
            return format!(
                "SixStar didn't put {} there. Move it out, then try again.",
                mod_place(path)
            );
        }
        Error::Edited(name) => {
            return format!(
                "The files of {name} were changed. Turn it off, or remove it and install it again."
            );
        }
        Error::Missing { name, file } => {
            return format!(
                "{name} is missing its file {file}. Turn it off, or remove it and add it again.{ANTIVIRUS}"
            );
        }
        Error::Helper { name } => {
            return format!(
                "{name} was changed or removed. Remove a mod that needs it, then install that mod again.{ANTIVIRUS}"
            );
        }
        #[cfg(windows)]
        Error::InUse(path) => return crate::engine::mods::in_use(path),
        Error::Linked(path) => {
            return format!(
                "{} is a link that can't be used. Use the real file or folder instead.",
                mod_place(path)
            );
        }
        Error::LostTools { target, .. } => {
            return format!(
                "The tools link in your data folder leads to {}, and there's no folder. Bring it \
                 back, or delete the link to download everything again.",
                mod_place(target)
            );
        }
        Error::TakenTools(place) => {
            return format!(
                "The tools link in your data folder leads to {}, where the game or SixStar's own \
                 settings are. Point it at another folder.",
                mod_place(place)
            );
        }
        Error::MovedTools => "The tools folder changed just now. Try again.",
        Error::OwnFolder(path) => {
            return format!(
                "Your own mods are in the way at {}. Move them out, or turn every mod off on the \
                 Mods page.",
                mod_place(path)
            );
        }
        Error::Prepared(path) => {
            return format!(
                "{} was changed by hand. Move it out, then press Play to make it again.",
                mod_place(path)
            );
        }
        Error::Cancelled | Error::Download(FetchError::Cancelled) => "Cancelled.",
        Error::Space(path) => {
            return format!(
                "The disk is full at {}. Free up space, then press Play again.",
                mod_place(path)
            );
        }
        Error::Download(FetchError::WrongSize { .. } | FetchError::WrongSha256 { .. }) => {
            "The download doesn't match the signed list."
        }
        Error::Download(FetchError::DiskFull { .. } | FetchError::NoSpace { .. }) => {
            "Not enough space for this mod. Free up space and try again."
        }
        Error::GameFile { .. } | Error::Download(FetchError::File { .. }) | Error::File(_) => {
            "Can't read or save the mod files. Check file permissions and free space."
        }
        Error::Download(_) => "The mod download failed. Check your connection and try again.",
    }
    .to_owned()
}

/// A file of the mods or of a prepared start as the person finds it from their data folder, also
/// where `tools` leads to another drive; any other path whole. Quoted, because a name somebody else
/// chose can hold characters that change the line.
#[cfg(target_os = "linux")]
fn mod_place(path: &Path) -> String {
    let own = |part: &std::path::Component<'_>| {
        matches!(part.as_os_str().to_str(), Some(".mods" | ".setup"))
    };
    let inside: std::path::PathBuf = path.components().skip_while(|part| !own(part)).collect();
    let shown = if inside.as_os_str().is_empty() {
        path.to_owned()
    } else {
        Path::new("tools").join(inside)
    };
    format!("{:?}", shown.to_string_lossy())
}

/// A file of the mods or of a prepared start on Windows, rendered once in `mods::place` for the
/// window and `--play` alike.
#[cfg(windows)]
use crate::engine::mods::place as mod_place;

/// G7: the person cancelled the downloads, or stopped what the setup was doing.
pub(crate) const STOPPED: &str = "Stopped. Press Play to resume.";

/// G7 to G18 for one part's download.
#[cfg(any(target_os = "linux", windows))]
fn fetch_error(part: setup::Part, version: &str, error: &FetchError) -> String {
    let label = part_label(part);
    let named = part_name(part, version);
    let host = |address: &str| {
        let address = reqwest::Url::parse(address).ok()?;
        address.host_str().map(str::to_owned)
    };
    match error {
        FetchError::Cancelled => STOPPED.to_owned(),
        FetchError::Busy { .. } => format!("Another SixStar window is getting {named}."),
        FetchError::NoConnection { address, .. } => host(address).map_or_else(
            || FAULT.to_owned(),
            |host| format!("{host} is unreachable. Check your network."),
        ),
        FetchError::Cut {
            received,
            size: all,
            ..
        } => format!(
            "The {label} download stopped at {} of {}. Press Play to resume.",
            size(*received, Round::Down),
            size(*all, Round::Up)
        ),
        FetchError::Status { address, status } => host(address).map_or_else(
            || FAULT.to_owned(),
            |host| match status {
                429 | 500..=599 => {
                    format!("{host} is busy and not sending {label}. Try again in a few minutes.")
                }
                _ => {
                    format!("{host} no longer offers {named}. Check for updates in Settings.")
                }
            },
        ),
        FetchError::WrongSize { address, .. } => host(address).map_or_else(
            || FAULT.to_owned(),
            |host| {
                format!(
                    "{host} sent {label} with the wrong size, so it wasn't used. Try again \
                     later."
                )
            },
        ),
        FetchError::WrongSha256 { .. } => {
            format!("The {label} download is corrupted.")
        }
        FetchError::NoSpace { missing, .. } => format!(
            "Not enough space for {label}. Free at least {}, or choose a different data folder \
             in Settings.",
            size(*missing, Round::Up)
        ),
        FetchError::DiskFull { .. } => disk_full(label),
        FetchError::File { source, .. }
            if matches!(
                source.kind(),
                std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded
            ) =>
        {
            disk_full(label)
        }
        FetchError::Archive { .. } => format!(
            "Can't unpack {named}. Check for updates in Settings, and send a report if it \
             keeps happening."
        ),
        FetchError::File { .. } => DATA_FOLDER_UNWRITABLE.to_owned(),
        #[cfg(windows)]
        FetchError::InUse { path } => crate::engine::mods::in_use(path),
        #[cfg(target_os = "linux")]
        FetchError::InUse { .. } => setup_in_use(),
        FetchError::NotHttps { .. } | FetchError::BadName { .. } | FetchError::NoAddress { .. } => {
            FAULT.to_owned()
        }
    }
}

/// G16.
#[cfg(any(target_os = "linux", windows))]
fn disk_full(label: &str) -> String {
    format!(
        "The drive filled up while getting {label}. Free some space, then press Play to resume."
    )
}

/// G18 and J8.
const DATA_FOLDER_UNWRITABLE: &str = "Can't write to the data folder. Choose a different one in \
                                      Settings.";

/// J1 to J8: the game folder and the exe could not be joined for larp.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn join_error(error: &JoinError, game_folder: &Path, known: &Known<'_>) -> String {
    match error {
        JoinError::Refused(refused) => data_folder_character(refused.character),
        JoinError::Original(original) => {
            let (which, game, title) =
                if stop_path(original).is_some_and(|path| path == game_folder) {
                    (Which::Folder, "game folder", "Game folder")
                } else {
                    (Which::Exe, "game exe", "Game exe")
                };
            let thing = match which {
                Which::Folder => "folder",
                Which::Exe => "file",
            };
            let missing = match which {
                Which::Folder => "Folder not found.",
                Which::Exe => "File not found.",
            };
            stop(original, which).map_or_else(
                || FAULT.to_owned(),
                |sentence| {
                    let sentence =
                        sentence.replace(&format!("This {thing}"), &format!("The {game}"));
                    match sentence.as_str() {
                        s if s == missing => format!("{title} not found."),
                        s if s == format!("No permission to read {thing}.") => {
                            format!("No permission to read the {game}.")
                        }
                        s if s == format!("Can't read {thing}.") => {
                            format!("Can't read the {game}.")
                        }
                        _ => sentence,
                    }
                },
            )
        }
        JoinError::NoConfig(_) => "The game folder is empty.".to_owned(),
        JoinError::ExeName(_) => {
            "The game's config file names an unusable exe. Copy the game folder again.".to_owned()
        }
        JoinError::Overlap { .. } => GAME_IN_DATA_FOLDER.to_owned(),
        JoinError::NotAFolder(path) | JoinError::Record(path) => {
            in_the_way(path.parent().unwrap_or(path), known.home)
        }
        JoinError::InTheWay(paths) => {
            let common = paths.iter().skip(1).fold(
                paths
                    .first()
                    .map(|path| path.parent().unwrap_or(path).to_path_buf()),
                |common, path| {
                    let common = common?;
                    common
                        .ancestors()
                        .find(|folder| path.starts_with(folder))
                        .map(Path::to_path_buf)
                },
            );
            in_the_way(common.as_deref().unwrap_or(known.data_folder), known.home)
        }
        JoinError::CrossDrive { .. } => "SixStar's data folder is on another \
                                         drive than the game's files. Move the data folder to \
                                         the game's drive in Storage, or turn on Developer Mode."
            .to_owned(),
        JoinError::Symlink(_) => "Windows won't let SixStar link the game's \
                                  files without Developer Mode or administrator rights. Turn on \
                                  Developer Mode, then press Play."
            .to_owned(),
        JoinError::Unusable {
            kind: std::io::ErrorKind::StorageFull,
            ..
        } => "The data folder's drive is full.".to_owned(),
        JoinError::Unusable { .. } => DATA_FOLDER_UNWRITABLE.to_owned(),
    }
}

/// J1: a character larp's start cannot pass lies in the data folder's path.
#[cfg(any(target_os = "linux", windows))]
fn data_folder_character(found: Character) -> String {
    format!(
        "Can't pass a data folder path with {} to larp. Choose a different data folder in \
         Settings.",
        character(found)
    )
}

/// J6.
#[cfg(any(target_os = "linux", windows))]
fn in_the_way(folder: &Path, home: Option<&Path>) -> String {
    format!(
        "Unknown files in {} are in the way. Move them out.",
        shown_path(folder, home)
    )
}

/// The path a search's stop names, where it names one.
#[cfg(any(target_os = "linux", windows))]
fn stop_path(stop: &Stop) -> Option<&Path> {
    match stop {
        Stop::Refused(refused) => Some(&refused.path),
        Stop::Missing(path)
        | Stop::NotAFolder(path)
        | Stop::ExeIsFolder(path)
        | Stop::ExeIsEmpty(path)
        | Stop::NotAProgram(path)
        | Stop::IsSixStar(path)
        | Stop::Unreadable { path, .. } => Some(path),
        Stop::Cancelled => None,
    }
}

/// D12: the run log could not be made.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn log_error(error: &LogError) -> String {
    match error {
        LogError::Folder { .. } | LogError::File { .. } => {
            "Can't write the game's log. Free some space, or choose a different data folder in \
             Settings."
                .to_owned()
        }
        LogError::Remove { .. } => FAULT.to_owned(),
    }
}

/// For a Windows start that could not be made: the window hands larp full paths.
#[cfg(windows)]
pub(crate) fn plan_error(error: &launch::PlanError) -> String {
    match error {
        launch::PlanError::NotAbsolute { .. } => FAULT.to_owned(),
    }
}

#[cfg(windows)]
pub(crate) fn game_error(error: &launch::StartError) -> String {
    match error {
        launch::StartError::AlreadyRunning => ALREADY_RUNNING.to_owned(),
        launch::StartError::File { path, source } => {
            graphics_file_refusal(path, source).unwrap_or_else(|| FAULT.to_owned())
        }
        launch::StartError::Start(_) => FAULT.to_owned(),
    }
}

/// C12, S3 and J1 for a start that could not be made; X1 for the rest, which the window refuses
/// before.
#[cfg(target_os = "linux")]
pub(crate) fn plan_error(error: &launch::PlanError, known: &Known<'_>) -> String {
    match error {
        launch::PlanError::NoWaylandSession => problem(&Problem::NoWaylandSession),
        launch::PlanError::Refused(refused) if refused.path.starts_with(known.data_folder) => {
            data_folder_character(refused.character)
        }
        launch::PlanError::Refused(refused) => {
            stop(&Stop::Refused(refused.clone()), Which::Folder).unwrap_or_else(|| FAULT.to_owned())
        }
        launch::PlanError::Colon { path } if is_extra(path, known.extra) => {
            colon_folder(path, None)
        }
        launch::PlanError::Colon { path } => stop(
            &Stop::Refused(crate::engine::find::Refused {
                path: path.clone(),
                character: Character::Colon,
            }),
            Which::Folder,
        )
        .unwrap_or_else(|| FAULT.to_owned()),
        launch::PlanError::NotUnicode { .. } => FAULT.to_owned(),
    }
}

/// Whether `path` is an extra folder or the target a link at one leads to.
#[cfg(target_os = "linux")]
fn is_extra(path: &Path, extra: &[std::path::PathBuf]) -> bool {
    extra.iter().any(|folder| {
        path == folder
            || path.starts_with(folder)
            || std::fs::canonicalize(folder)
                .is_ok_and(|real| path == real || path.starts_with(&real))
    })
}

/// R15, B1 to B11 and A1 to A4 for a game that did not start.
#[cfg(target_os = "linux")]
pub(crate) fn game_error(error: &launch::StartError, known: &Known<'_>) -> String {
    match error {
        launch::StartError::AlreadyRunning => ALREADY_RUNNING.to_owned(),
        launch::StartError::Sandbox(error) => sandbox_error(error, known),
        launch::StartError::Sound(error) => sound_error(error),
        launch::StartError::Tools(error) => mod_error(error),
        launch::StartError::File { path, source } => {
            graphics_file_refusal(path, source).unwrap_or_else(|| FAULT.to_owned())
        }
        launch::StartError::Start(_) => FAULT.to_owned(),
    }
}

/// B1 to B11.
#[cfg(target_os = "linux")]
fn sandbox_error(error: &sandbox::Error, known: &Known<'_>) -> String {
    use sandbox::Error;
    let problems = known
        .report
        .map_or(&[][..], |report| report.problems.as_slice());
    let extra = |path: &Path| known.extra.iter().any(|folder| folder == path);
    match error {
        Error::BubblewrapMissing => {
            let package = problems.iter().find_map(|problem| match problem {
                Problem::MissingProgram {
                    program: "bwrap",
                    package,
                } => *package,
                _ => None,
            });
            missing_program("bwrap", package)
        }
        Error::NamespacesForbidden { .. } => {
            let rule = problems
                .iter()
                .find_map(|problem| match problem {
                    Problem::NamespacesForbidden { rule, .. } => Some(*rule),
                    _ => None,
                })
                .unwrap_or(NamespaceRule::Kernel);
            problem(&Problem::NamespacesForbidden {
                message: String::new(),
                rule,
            })
        }
        Error::NotAFullPath(path) | Error::Missing(path) | Error::Unreadable { path, .. }
            if extra(path) =>
        {
            EXTRA_FOLDER_TO_FIX.to_owned()
        }
        Error::Colon(path) => colon_folder(path, known.home),
        Error::Protected { folder, .. } if extra(folder) => EXTRA_FOLDER_TO_FIX.to_owned(),
        Error::Overlap { folder, other } if extra(folder) || extra(other) => {
            EXTRA_FOLDER_TO_FIX.to_owned()
        }
        Error::Variable(name) => refused_variable(&name.to_string_lossy()),
        Error::NoWaylandSocket(_) => {
            "Can't connect to your Wayland session. Log out and back in.".to_owned()
        }
        Error::Setup { .. } => "Couldn't set up the sandbox, so the game wasn't started. Open \
                                Logs to see why."
            .to_owned(),
        Error::Start(_) => "The sandbox failed to start, so the game wasn't started. Open Logs to \
                            see why."
            .to_owned(),
        Error::Protected { .. }
        | Error::Overlap { .. }
        | Error::NotAFullPath(_)
        | Error::Missing(_)
        | Error::Unreadable { .. }
        | Error::OutputIsATerminal
        | Error::Unwatched
        | Error::Node(_) => FAULT.to_owned(),
    }
}

/// The line after a game the launcher stopped because a device took the place of a controller the
/// game was given.
#[cfg(target_os = "linux")]
pub(crate) fn breach(breach: &sandbox::Breach) -> &'static str {
    match breach {
        sandbox::Breach::Taken { .. } => {
            "The game was stopped because a keyboard, mouse or other new device \
             took a controller's place."
        }
        sandbox::Breach::Lost => {
            "The game was stopped because its controllers could no longer be \
             watched."
        }
    }
}

/// Beside Play while a game runs without the controllers plugged in, because they could not be
/// watched.
#[cfg(target_os = "linux")]
pub(crate) const PADS_UNWATCHED: &str =
    "The game started without controllers because they couldn't be watched.";

/// A1 to A4.
#[cfg(target_os = "linux")]
fn sound_error(error: &audio::Error) -> String {
    match error {
        audio::Error::Missing(program) => missing_program(program.name(), None),
        audio::Error::Failed(_) | audio::Error::Setup(_) => {
            "Game sound failed to start, so the game wasn't started. Open Logs if it keeps \
             failing."
                .to_owned()
        }
        audio::Error::Ended => {
            "The sandbox closed before game sound was ready, so the game wasn't started.".to_owned()
        }
        audio::Error::NoAnswer => {
            "Game sound didn't respond in time, so the game wasn't started.".to_owned()
        }
    }
}

/// Name the chosen build when the list still names it, otherwise show its ID.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn files_error(error: &setup::FilesError, maker: Option<Maker>) -> String {
    match (error, maker) {
        (
            setup::FilesError::BuildNotForCard {
                name,
                cards: OtherCards::Of(makers),
            },
            _,
        ) => format!("{name} needs {}. Pick another build.", card_of_any(makers)),
        (setup::FilesError::BuildNotForSystem { name, systems }, _) => {
            format!(
                "{name} is made for {}. Pick another build.",
                listed_systems(systems)
            )
        }
        (
            setup::FilesError::BuildNotForCard {
                name,
                cards: OtherCards::NotOf(maker),
            },
            _,
        ) => format!(
            "{name} isn't for {} cards. Pick another build.",
            listed_maker(*maker)
        ),
        (setup::FilesError::NoLarpForCard, Some(maker)) if maker != Maker::Other => {
            no_larp_for(maker)
        }
        #[cfg(windows)]
        (setup::FilesError::NoLarpForWindows, Some(maker)) if maker != Maker::Other => {
            no_larp_for(maker)
        }
        (
            setup::FilesError::BuildNotInstalled {
                name: Some(name), ..
            },
            _,
        ) => build_not_installed(name),
        (setup::FilesError::BuildIncomplete { name }, _) => {
            format!("{name}'s files are missing or changed. Repair it on the Builds page.")
        }
        (setup::FilesError::BuildNotConfirmed { name }, _) => {
            format!("{name} isn't confirmed yet. Confirm it on Builds.")
        }
        (setup::FilesError::BuildBlocked { name, text }, _) => build_blocked(name, text),
        // Play asks whether to start it anyway. PLACEHOLDER(copy)
        (setup::FilesError::BuildBroken { name, text }, _) => {
            format!("{}: {text}", printable(name))
        }
        #[cfg(windows)]
        (setup::FilesError::InUse { path }, _) => crate::engine::mods::in_use(path),
        (setup::FilesError::BuildNotInstalled { id, name: None }, _) => build_no_longer_offered(id),
        _ => FAULT.to_owned(),
    }
}

#[cfg(any(target_os = "linux", windows))]
fn no_larp_for(maker: Maker) -> String {
    format!(
        "No larp release for {} cards on this system yet.",
        maker_name(maker)
    )
}

/// The title of the panel after a crash nobody knows the cause of.
pub(crate) const CRASHED: &str = "The game crashed";

/// R11: larp's own words for how it ended.
pub(crate) fn meaning(known: watch::Known) -> String {
    format!("larp says: {}", known.larp_words())
}

/// Beside the button that gives one setting this value and starts again, both as the Graphics tab
/// shows them.
pub(crate) fn fix_changes(setting: &Setting) -> String {
    let label = setting
        .allowed()
        .and_then(|allowed| allowed.f10.as_ref())
        .map_or_else(|| setting.name(), |option| option.label);
    let value = match setting.value() {
        "default" => graphics_default_value(),
        value => value,
    };
    format!("{label}: {value}")
}

/// Once a report is on the clipboard.
pub(crate) const REPORT_COPIED: &str = "Report copied.";

/// The tip of the last game's average frames, which stand beside it.
pub(crate) fn last_frames(lowest: u32) -> String {
    format!("Last game's average. Lowest: {lowest} FPS. Generated frames excluded.")
}

/// The tip of the last game's video memory, which stands beside it.
pub(crate) const LAST_MEMORY: &str = "Most video memory the last game used.";

/// What the last start left out of what the person saved, `None` where that is nothing. Names the
/// first few: the line stands between Play's bar and the stars.
pub(crate) fn settings_left_out(names: &[String]) -> Option<String> {
    const NAMED: usize = 3;
    const LONGEST: usize = 40;
    let mut shown: Vec<String> = Vec::new();
    for name in names {
        let path = Path::new(name);
        // An installed Proton goes by its folder's name, as its page shows it.
        let name = path
            .file_name()
            .filter(|_| path.is_absolute())
            .map_or_else(|| name.clone(), |name| name.to_string_lossy().into_owned());
        let mut name = printable(&name);
        if let Some((end, _)) = name.char_indices().nth(LONGEST) {
            name.truncate(end);
            name.push_str("...");
        }
        if !shown.contains(&name) {
            shown.push(name);
        }
    }
    let more = shown.len().saturating_sub(NAMED);
    shown.truncate(NAMED);
    let shown = shown.join(", ");
    match (shown.is_empty(), more) {
        (true, _) => None,
        (false, 0) => Some(format!("Settings left out: {shown}.")),
        (false, more) => Some(format!("Settings left out: {shown} and {more} more.")),
    }
}

/// An amount of memory as it is sold: to the nearest whole GB.
pub(crate) fn whole_gb(bytes: u64) -> u32 {
    u32::try_from(bytes.saturating_add(GIB / 2) / GIB).unwrap_or(u32::MAX)
}

fn memory_sold(bytes: u64) -> String {
    match whole_gb(bytes) {
        0 => amount(bytes),
        gigabytes => format!("{gigabytes}{NO_BREAK_SPACE}GB"),
    }
}

/// P2 and P3.
pub(crate) fn preset_advice(advice: preset::Advice) -> String {
    match advice {
        preset::Advice::LittleRam(ram) => format!(
            "With {} of RAM, busy scenes can stutter. Close other programs while playing.",
            memory_sold(ram)
        ),
        preset::Advice::FewThreads(threads) => {
            format!("With {threads} CPU threads, busy scenes can stutter.")
        }
    }
}

/// U19: the chosen preset of the id `gone` is on the list no more, and `new` counts.
pub(crate) fn preset_gone(gone: &str, new: &str) -> String {
    // The list that named it is gone too: an id is the name in small letters.
    let old: Vec<String> = gone
        .split('-')
        .map(|word| {
            let mut letters = word.chars();
            letters.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(letters).collect()
            })
        })
        .collect();
    format!(
        "{} is no longer available. {new} was picked for your card.",
        old.join(" ")
    )
}

/// U19: the own preset named `gone` is no longer there, and `new` counts.
pub(crate) fn own_preset_gone(gone: &str, new: &str) -> String {
    format!("{gone} is no longer available. {new} was picked for your card.")
}

/// The tip of the star on the preset SixStar recommends.
pub(crate) fn recommended_for(card: &str, memory_gb: u32) -> String {
    format!("Recommended for your {card}, {memory_gb}{NO_BREAK_SPACE}GB.")
}

/// Under the preset's name where no card decided it.
pub(crate) fn unknown_card(card: Option<&str>) -> String {
    match card {
        Some(card) => format!("{card} of unknown memory: lightest preset."),
        None => "Unknown card: lightest preset.".to_owned(),
    }
}

/// The frames of the preset, marked as an estimate on another card than the one measured.
pub(crate) fn frames(frames: &preset::Frames) -> String {
    let preset::Frames {
        frames,
        card,
        measured,
        ..
    } = frames;
    if *measured {
        format!("{frames:.0} FPS average, measured on this card ({card}).")
    } else {
        format!("Estimate: {frames:.0} FPS average, measured on {card}.")
    }
}

/// The low-memory box under the preset.
pub(crate) fn low_memory(short: &Short) -> String {
    format!(
        "{} of video memory, {} needed. The game may run poorly or not at all.",
        size(short.found, Round::Down),
        size(u64::from(short.needed) << 20, Round::Up)
    )
}

/// P4.
pub(crate) fn unusable_change(setting: &str) -> String {
    format!("Your change to {setting} isn't supported in this version.")
}

/// U6.
pub(crate) const NEWER_SIXSTAR_NEEDED: &str =
    "Latest updates require a newer SixStar. Download it from the SixStar page.";
/// U8.
pub(crate) const UPDATES_DAMAGED: &str =
    "Saved updates are damaged. SixStar uses the built-in ones until you check again.";
/// U10.
pub(crate) const UNKNOWN_SETTINGS: &str = "Some new presets or fixes require a newer SixStar.";
/// U23.
pub(crate) const ANSWER_NOT_SAVED: &str = "Couldn't save your answer.";
/// U14.
const ALL_SHADERS_AGAIN: &str = "All shaders compile again, for 10 to 30 minutes.";
/// U14, for a part of them.
const SOME_SHADERS_AGAIN: &str = "Some shaders compile again.";
/// U13, for a version larp calls a test build.
const TEST_BUILD: &str = "larp calls it a test build.";

/// U9.
pub(crate) fn no_updates_since(date: Date) -> String {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let Date { year, month, day } = date;
    let date = usize::from(month)
        .checked_sub(1)
        .and_then(|month| MONTHS.get(month))
        .map_or_else(
            || format!("{year}-{month:02}-{day:02}"),
            |month| format!("{day} {month} {year}"),
        );
    format!("No updates received since {date}. Check your network, then check again.")
}

/// What a check for updates brought beside the versions to take, or why it failed, U2 to U7, U11 and
/// U12. `daily`: the next check comes by itself. `None` where there is nothing to say.
pub(crate) fn checked(checked: &Checked, daily: bool) -> Option<String> {
    let retrying = |sentence: &str| {
        if daily {
            format!("{sentence} Retrying tomorrow.")
        } else {
            sentence.to_owned()
        }
    };
    Some(match checked {
        Checked::New(news) => {
            let what = match (news.presets, news.fixes) {
                (false, 0) => return None,
                (true, 0) => "new presets".to_owned(),
                (false, 1) => "1 new crash fix".to_owned(),
                (false, count) => format!("{count} new crash fixes"),
                (true, 1) => "new presets and 1 crash fix".to_owned(),
                (true, count) => format!("new presets and {count} crash fixes"),
            };
            format!("From the next start: {what}.")
        }
        Checked::UpToDate { .. } => return None,
        Checked::Refused(refusals) => {
            let one = |is: fn(&Refused) -> bool| refusals.iter().any(|refusal| is(&refusal.why));
            if one(|why| matches!(why, Refused::NewerFormat { .. })) {
                NEWER_SIXSTAR_NEEDED.to_owned()
            } else if one(|why| {
                matches!(
                    why,
                    Refused::NotKept { .. } | Refused::KeptUnreadable { .. }
                )
            }) {
                "Couldn't save updates to the settings folder.".to_owned()
            } else if one(|why| {
                matches!(
                    why,
                    Refused::NoSignature
                        | Refused::BadSignature
                        | Refused::ForeignKey
                        | Refused::Changed
                )
            }) {
                "The update list has an invalid signature and was ignored.".to_owned()
            } else {
                retrying("Can't read the update list.")
            }
        }
        Checked::NoAnswer { .. } => retrying("No update server responded."),
        Checked::AfterTheGame => "Updates are checked after the game ends.".to_owned(),
    })
}

/// The name of what an offer brings.
pub(crate) fn offered(what: Offered) -> &'static str {
    match what {
        Offered::Larp => OFFICIAL_BUILD,
        Offered::Proton => "Proton",
    }
}

/// U14 and what larp calls a test build, under the row of the offer.
pub(crate) fn offer_notes(shaders: Recompile, test_build: bool) -> String {
    [test_build.then_some(TEST_BUILD), shaders_again(shaders)]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Beside Play once an offer is taken: Play brings it.
pub(crate) fn offer_taken(what: Offered, version: &str) -> String {
    format!("Press Play to install {} {version}.", offered(what))
}

/// What a screen reader calls the button that brings `name` up to `version`.
pub(crate) fn update_name(name: &str, version: &str) -> String {
    format!("Update {name} to {version}")
}

/// What a screen reader calls the button that stops the download of `name`.
pub(crate) fn cancel_name(name: &str) -> String {
    format!("Cancel the download of {name}")
}

/// How long ago the last check ended, beside the button that asks them.
pub(crate) fn checked_ago(at: SystemTime, now: SystemTime) -> String {
    format!("Checked {}", ago(at, now).to_lowercase())
}

/// Under a version whose files are not as they were installed: the button beside it brings them
/// again.
pub(crate) const FILES_DAMAGED: &str = "Files are missing or changed.";

/// Under a version whose maker put another file in its place.
pub(crate) const FILE_CHANGED: &str = "Its maker changed the file of this version.";

/// Under a version the person took: its files are not here yet.
pub(crate) const COMES_WITH_PLAY: &str = "Installs with the next Play.";

/// Beside a Proton of the person's own: the newer one that SixStar tested.
pub(crate) fn other_proton(version: &str) -> String {
    format!("SixStar tested {version}.")
}

/// U21, under the version: a file replaced the running launcher's.
pub(crate) const REPLACED: &str = "Installed.";

/// U21: the button of the updated notice; buttons stand in capitals.
pub(crate) const RELAUNCH: &str = "RELAUNCH";

/// What a screen reader calls it.
pub(crate) const RELAUNCH_NAME: &str = "Relaunch SixStar";

/// What brings a package install its newer version: the package manager, by name where one is
/// known.
pub(crate) fn package_update(manager: Option<PackageManager>) -> String {
    match manager {
        Some(manager) => format!("Update it with {}.", manager.name()),
        None => "Update it with your package manager.".to_owned(),
    }
}

/// Why Relaunch waits, beside its dimmed button.
pub(crate) fn relaunch_waits(what: RelaunchWait) -> String {
    match what {
        RelaunchWait::GameRuns => "Relaunch waits while the game runs.".to_owned(),
        RelaunchWait::GameGettingReady => "Relaunch waits while the game gets ready.".to_owned(),
        RelaunchWait::SixstarBusy => "Relaunch waits while SixStar gets things ready.".to_owned(),
        #[cfg(target_os = "linux")]
        RelaunchWait::WinecfgOpen => "Relaunch waits while winecfg is open.".to_owned(),
        RelaunchWait::BuildWork => {
            "Relaunch waits while a build is installed or removed.".to_owned()
        }
        #[cfg(any(target_os = "linux", windows))]
        RelaunchWait::ModWork => "Relaunch waits while a mod changes.".to_owned(),
        RelaunchWait::Clearing => "Relaunch waits while files are cleared.".to_owned(),
        RelaunchWait::Finishing => {
            "Relaunch waits while SixStar finishes what you asked for.".to_owned()
        }
    }
}

/// What Relaunch waits for before it closes the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RelaunchWait {
    GameRuns,
    GameGettingReady,
    SixstarBusy,
    #[cfg(target_os = "linux")]
    WinecfgOpen,
    BuildWork,
    #[cfg(any(target_os = "linux", windows))]
    ModWork,
    Clearing,
    /// Something the person asked for whose outcome a closed window would lose: a search from a
    /// path they typed, a change of the saves, an export or import, an answer about the game's
    /// settings or the shortcut in Steam.
    Finishing,
}

/// What a failed replacement or relaunch tells the window: its sentence, and whether trying
/// again can help.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Failure {
    pub(crate) sentence: String,
    pub(crate) retry: bool,
}

/// The row's state once a replacement failed, in the place of the version's news: the old launcher
/// is still the one at the path. The sentence of the failure says only why.
pub(crate) const NOT_REPLACED: &str = "Update not installed.";

/// A replacement failed and the list in use names no newer SixStar for this system any more, so
/// there is nothing to try again.
pub(crate) const OFFER_GONE: &str = "This update is no longer offered.";

/// Relaunch would close the window over a change that could not be saved.
pub(crate) const RELAUNCH_UNSAVED: &str = "Your last change isn't saved, and Relaunch would lose it. Check the settings folder and try Relaunch again.";

/// The bytes of the new launcher are not the listed ones.
const UPDATE_DAMAGED: &str = "The download was damaged. Try again.";
/// Another window downloads or replaces the launcher, or this one still removes the last backup.
const UPDATE_BUSY: &str = "Another SixStar update is still running. Try again in a moment.";
/// The file at SixStar's path is no longer this program.
const LAUNCHER_MOVED: &str =
    "The SixStar file was moved or replaced. Close this window and start SixStar again.";
/// The system refused a step for a reason that only the log names.
const REPLACE_FAILED: &str = "SixStar couldn't replace its own file. Try again, or download the \
                              new version from the SixStar page.";
/// Another program holds the downloaded launcher open past the wait.
const LAUNCHER_FILE_OPEN: &str =
    "The new SixStar's file is still open in another program. Close it and try again.";

/// U21: what stands in the way of a replacement and what the person can do; the exact cause goes to
/// the log. `None` for a download the person cancelled, which shows no error, and for the listed
/// update another launcher already put at the path, which the window starts with Relaunch.
pub(crate) fn replace_error(error: &ReplaceError, home: Option<&Path>) -> Option<Failure> {
    let (sentence, retry) = match error {
        // The listed update already lies at the path, put there by another launcher: the window
        // starts it with Relaunch instead of showing a failure.
        ReplaceError::AlreadyReplaced { .. } => return None,
        ReplaceError::Download(error) => (replace_download(error, home)?, true),
        ReplaceError::NotReplaceable { installation } => not_replaceable(installation, home),
        ReplaceError::OfferChanged => (
            "The update changed just now. Check the new version, then try again.".to_owned(),
            true,
        ),
        ReplaceError::UnderWay => (UPDATE_BUSY.to_owned(), true),
        ReplaceError::PendingElsewhere { path } => (
            format!(
                "Another SixStar at {} has an update waiting. Start that one once, then try again.",
                shown_path(path, home)
            ),
            true,
        ),
        ReplaceError::RecordUnreadable { newer: true, .. } => (
            "A newer SixStar has an update waiting. Start that one once, then try again."
                .to_owned(),
            true,
        ),
        ReplaceError::RecordUnreadable {
            newer: false, path, ..
        } => (
            format!(
                "{} can't be read. Delete it and try again.",
                shown_path(path, home)
            ),
            true,
        ),
        ReplaceError::TemporaryTaken { path } => (
            format!(
                "{} is in the way. Move it and try again.",
                shown_path(path, home)
            ),
            true,
        ),
        ReplaceError::Lock { path, .. } => (unwritable(path.parent().unwrap_or(path), home), true),
        ReplaceError::NotWritable { path } => (unwritable(path, home), true),
        ReplaceError::DiskFull { path } => (no_space(path, home), true),
        ReplaceError::WrongBytes { .. } | ReplaceError::TemporaryChanged { .. } => {
            (UPDATE_DAMAGED.to_owned(), true)
        }
        ReplaceError::Read { .. } | ReplaceError::Io { .. } => (REPLACE_FAILED.to_owned(), true),
        ReplaceError::PathChanged { .. } => (LAUNCHER_MOVED.to_owned(), false),
        // Windows: the old file was moved aside and could not be moved back. Without both names the
        // person could not start SixStar again.
        ReplaceError::Displaced { path, kept, .. } => (
            format!(
                "The new version can't be put in place, and your old SixStar is now at {}. This window still works; rename that file to {} before you close it.",
                shown_path(kept, home),
                shown_path(
                    Path::new(path.file_name().unwrap_or(path.as_os_str())),
                    None
                )
            ),
            false,
        ),
    };
    Some(Failure { sentence, retry })
}

/// Why this copy of SixStar cannot replace itself and what to use instead, and whether trying again
/// can help.
fn not_replaceable(installation: &Installation, home: Option<&Path>) -> (String, bool) {
    match installation {
        Installation::Package { manager, .. } => (package_update(*manager), false),
        Installation::Development { .. } => (
            "This is a development build. Use a release build instead.".to_owned(),
            false,
        ),
        // It became replaceable since.
        Installation::Replaceable { .. } => (REPLACE_FAILED.to_owned(), true),
        Installation::Unclear { path, reason } => match reason {
            Unclear::PathChanged => (LAUNCHER_MOVED.to_owned(), false),
            Unclear::Linked => (
                "Another file is linked to this SixStar. Remove the link and try again.".to_owned(),
                true,
            ),
            Unclear::Bundle => (
                "SixStar can't replace itself inside an app bundle. Download the new version from \
                 the SixStar page."
                    .to_owned(),
                false,
            ),
            Unclear::NotWritable => (unwritable(path.parent().unwrap_or(path), home), true),
        },
    }
}

/// Why the download inside a replacement did not come; `None` for one the person cancelled.
fn replace_download(error: &LauncherError, home: Option<&Path>) -> Option<String> {
    Some(match error {
        LauncherError::NoFile => NO_LAUNCHER_FILE.to_owned(),
        LauncherError::Damaged { .. } => UPDATE_DAMAGED.to_owned(),
        LauncherError::Place { path, .. } => unwritable(path.parent().unwrap_or(path), home),
        LauncherError::Fetch { source, .. } => match source {
            FetchError::Cancelled => return None,
            FetchError::NoConnection { address, .. } => host_of(address).map_or_else(
                || "The update server is unreachable. Check your network.".to_owned(),
                |host| format!("{host} is unreachable. Check your network."),
            ),
            FetchError::Status { address, .. } => host_of(address).map_or_else(
                || "The update server didn't answer properly. Try again later.".to_owned(),
                |host| format!("{host} didn't answer properly. Try again later."),
            ),
            FetchError::Cut { .. } => "The download broke off. Try again.".to_owned(),
            FetchError::Busy { .. } => UPDATE_BUSY.to_owned(),
            FetchError::NoSpace { path, .. } | FetchError::DiskFull { path } => {
                no_space(path, home)
            }
            FetchError::File { path, .. } => unwritable(path, home),
            FetchError::InUse { .. } => LAUNCHER_FILE_OPEN.to_owned(),
            FetchError::WrongSize { .. }
            | FetchError::WrongSha256 { .. }
            | FetchError::Archive { .. } => UPDATE_DAMAGED.to_owned(),
            FetchError::NotHttps { .. }
            | FetchError::BadName { .. }
            | FetchError::NoAddress { .. } => REPLACE_FAILED.to_owned(),
        },
    })
}

/// A file or folder of a replacement that cannot be written.
fn unwritable(path: &Path, home: Option<&Path>) -> String {
    format!(
        "Can't write to {}. Check the folder's permissions and try again.",
        shown_path(path, home)
    )
}

/// A file or folder of a replacement whose drive is full.
fn no_space(path: &Path, home: Option<&Path>) -> String {
    format!(
        "Not enough space at {}. Free up space and try again.",
        shown_path(path, home)
    )
}

/// U21: every way Relaunch fails to start the new file, saying what stays and what the person can
/// do. `retry` says whether pressing Relaunch again can help.
pub(crate) fn relaunch_error(error: &RelaunchError, home: Option<&Path>) -> Failure {
    match error {
        RelaunchError::NoRecord => Failure {
            sentence: "The update is no longer waiting to start; this window stays open. Close it and open SixStar yourself.".to_owned(),
            retry: false,
        },
        RelaunchError::RecordUnreadable { .. } => Failure {
            sentence: "The update record can't be read; the new version wasn't started. This window still works; close it and open SixStar yourself.".to_owned(),
            retry: false,
        },
        RelaunchError::Changed { path } => Failure {
            // Another window's newer update is fine to start; any other file is not.
            sentence: format!(
                "The file at {} isn't the update SixStar put there; it wasn't started. This window still works. If another SixStar window updated it, start SixStar again; otherwise put the update file back.",
                shown_path(path, home)
            ),
            retry: true,
        },
        RelaunchError::Missing { path } => Failure {
            // As when the drive was unplugged.
            sentence: format!(
                "The new SixStar isn't at {} any more; it wasn't started. This window still works; bring the file or its drive back and try Relaunch again.",
                shown_path(path, home)
            ),
            retry: true,
        },
        RelaunchError::Read { path, .. } => Failure {
            sentence: format!(
                "The new version at {} can't be read; it wasn't started. This window still works; check the file can be read and try Relaunch again.",
                shown_path(path, home)
            ),
            retry: true,
        },
        RelaunchError::Spawn { path, .. } => Failure {
            sentence: format!(
                "The new SixStar at {} can't start. This window still works; check the file can run, then try Relaunch again or start it yourself.",
                shown_path(path, home)
            ),
            retry: true,
        },
    }
}

/// The name of a tab of Settings in their list; `None` for a group, which stands inside a tab under
/// a heading of its own.
pub(crate) fn tab(section: Section) -> Option<&'static str> {
    Some(match section {
        Section::Graphics => "Graphics",
        Section::Proton => "Proton",
        Section::Storage => "Storage",
        Section::Updates => "Updates",
        Section::Launcher => "Launcher",
        Section::Safety | Section::Folders | Section::Sources => return None,
    })
}

/// U16.
pub(crate) fn getting_launcher(percent: u8) -> String {
    format!("Downloading: {percent}%")
}

/// In place of the download's button while a clear holds the data folder.
pub(crate) const LAUNCHER_WAITS: &str = "The download waits until the files are cleared.";

/// U17, as it stands while the new launcher is a file beside this one.
pub(crate) fn launcher_saved(version: &str, folder: &Path, home: Option<&Path>) -> String {
    format!(
        "SixStar {version} saved to {}. Close this window and start the shiny new file.",
        shown_path(folder, home)
    )
}

/// U21, under the version.
pub(crate) const NO_LAUNCHER_FILE: &str = "No download for this system yet.";

/// U18, U21 and U22, or why the download did not come. `None` for one the person cancelled.
pub(crate) fn launcher_error(error: &LauncherError, home: Option<&Path>) -> Option<String> {
    Some(match error {
        LauncherError::NoFile => FAULT.to_owned(),
        LauncherError::Damaged { version, .. } => {
            format!("The SixStar {version} download was corrupted and deleted.")
        }
        LauncherError::Place { path, .. } => {
            let folder = path.parent().unwrap_or(path);
            format!("Couldn't save to {}.", shown_path(folder, home))
        }
        LauncherError::Fetch { source, version } => match source {
            FetchError::Cancelled => return None,
            FetchError::NoConnection { address, .. } | FetchError::Status { address, .. } => {
                host_of(address).map_or_else(
                    || FAULT.to_owned(),
                    |host| format!("{host} is unreachable. Check your network."),
                )
            }
            FetchError::Cut { .. } => {
                format!("The SixStar {version} download was cut off. Try again.")
            }
            FetchError::Busy { .. } => {
                format!("Another SixStar window is getting SixStar {version}.")
            }
            FetchError::NoSpace { .. } | FetchError::DiskFull { .. } => {
                "The data folder's drive is full.".to_owned()
            }
            FetchError::File { .. } => DATA_FOLDER_UNWRITABLE.to_owned(),
            FetchError::InUse { .. } => LAUNCHER_FILE_OPEN.to_owned(),
            FetchError::WrongSize { .. }
            | FetchError::WrongSha256 { .. }
            | FetchError::Archive { .. }
            | FetchError::NotHttps { .. }
            | FetchError::BadName { .. }
            | FetchError::NoAddress { .. } => FAULT.to_owned(),
        },
    })
}

/// Who says that a setting's value is right, and the `preset`'s value beside the person's.
pub(crate) fn source(source: Source, preset: Option<&str>) -> String {
    let said = match source {
        Source::Larp => "Recommended by larp.",
        Source::Measured => "Measured by SixStar.",
        Source::Person => match preset {
            Some(value) => return format!("Yours. Preset: {value}."),
            None => "Yours.",
        },
        Source::Own => "From your preset.",
        Source::Sixstar => "SixStar's default.",
        Source::Default => "larp's default.",
        Source::Proton => "Set in Settings > Proton.",
        Source::LarpMenu => "Set in larp's own menu.",
    };
    said.to_owned()
}

/// Why an own preset's name or operation was refused, beside the name field.
pub(crate) fn preset_error(error: preset::PresetError) -> String {
    match error {
        preset::PresetError::EmptyName => "Enter a name for the preset.".to_owned(),
        preset::PresetError::LongName => "The name can have at most 64 characters.".to_owned(),
        preset::PresetError::ControlCharacter => {
            "The name has a hidden character. Take it out.".to_owned()
        }
        preset::PresetError::ListName => {
            "One of SixStar's presets already has that name.".to_owned()
        }
        preset::PresetError::OwnName => "Another of your presets already has that name.".to_owned(),
        preset::PresetError::UnknownOwn | preset::PresetError::UnknownListed => {
            "That preset is no longer there.".to_owned()
        }
    }
}

/// Where an exported settings file was saved, the file's path with the home part shown as `~`.
pub(crate) fn export_saved(path: &Path, home: Option<&Path>) -> String {
    format!("Saved to {}.", shown_path(path, home))
}

/// Why a typed place for a file is not taken.
pub(crate) const NOT_A_FULL_PATH: &str = "Enter a full path.";

/// Why the exported settings file was not written.
pub(crate) fn export_failed(error: &io::Error) -> String {
    match error.kind() {
        std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded => {
            "The drive is full, so the settings file wasn't saved. Free some space and try again."
                .to_owned()
        }
        std::io::ErrorKind::IsADirectory | std::io::ErrorKind::InvalidInput => {
            "That place isn't a file. Choose another one.".to_owned()
        }
        _ => "Couldn't save the settings file there. Check the folder and try again.".to_owned(),
    }
}

/// Why an import file was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ImportProblem {
    Unreadable,
    TooLarge,
    NotSettings,
}

/// The same in the line under the preset card.
pub(crate) fn import_failed(problem: ImportProblem) -> String {
    match problem {
        ImportProblem::Unreadable => "Couldn't read that file. Choose a file you exported.",
        ImportProblem::TooLarge => "That file is too large to be a settings file.",
        ImportProblem::NotSettings => "That file isn't a settings file.",
    }
    .to_owned()
}

/// Why an import skipped a name that the Proton page's switches own.
#[cfg(target_os = "linux")]
const IMPORT_PROTON_SWITCHES: &str = "The Proton page sets HDR, ntsync and its other switches.";
/// The same where there is no Proton page: the switches are left out all the same.
#[cfg(not(target_os = "linux"))]
const IMPORT_PROTON_SWITCHES: &str = "HDR, ntsync and SixStar's other switches are left out here.";

/// For a settings file that held only names the launcher leaves out, or none.
const NOTHING_IMPORTED: &str = "Nothing was imported.";

/// The line under the preset after an import. `proton_switches` says a skipped name is one the
/// Proton page's switches own.
pub(crate) fn import_done(
    imported: usize,
    skipped: usize,
    proton_switches: bool,
    custom: usize,
) -> String {
    let setting = |count: usize| {
        if count == 1 {
            "1 setting".to_owned()
        } else {
            format!("{count} settings")
        }
    };
    let custom = if custom == 0 {
        String::new()
    } else {
        format!(" {custom} under {OWN_SETTINGS}, at the end.")
    };
    let reason = if proton_switches {
        format!(" {IMPORT_PROTON_SWITCHES}")
    } else {
        String::new()
    };
    if imported == 0 {
        return if skipped == 0 {
            format!("{NOTHING_IMPORTED}{reason}")
        } else {
            format!("{NOTHING_IMPORTED} {} left out.{reason}", setting(skipped))
        };
    }
    if skipped == 0 {
        format!("Imported {}.{custom}", setting(imported))
    } else if proton_switches {
        format!(
            "Imported {}. {} left out. {IMPORT_PROTON_SWITCHES}{custom}",
            setting(imported),
            setting(skipped)
        )
    } else {
        format!(
            "Imported {}. {} left out.{custom}",
            setting(imported),
            setting(skipped)
        )
    }
}

/// Why keeping or going back did not work, in the changed-in-game question.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn changes_error(error: &crate::engine::launch::graphics::Error) -> String {
    match error {
        crate::engine::launch::graphics::Error::Busy => {
            "The game is still running. Close it first.".to_owned()
        }
        crate::engine::launch::graphics::Error::File { .. } => {
            "Couldn't use the game's settings files. Check your data folder and try again."
                .to_owned()
        }
    }
}

/// The lines beside Play when a start was refused because of the game's settings files.
#[cfg(any(target_os = "linux", windows))]
pub(crate) const GRAPHICS_IN_THE_WAY: &str = "A link or folder is in the way of the game's settings files. Move it out, then press Play again.";
#[cfg(any(target_os = "linux", windows))]
pub(crate) const GRAPHICS_TOO_LARGE: &str =
    "The game's settings file is too large to read. Shrink or remove it, then press Play again.";
#[cfg(any(target_os = "linux", windows))]
pub(crate) const GRAPHICS_UNREADABLE: &str = "The game's settings files can't be read. Check them in the data folder, then press Play again.";
#[cfg(any(target_os = "linux", windows))]
pub(crate) const GRAPHICS_FULL: &str = "The drive is full, so the game's settings files weren't written. Free some space, then press Play again.";
#[cfg(any(target_os = "linux", windows))]
pub(crate) const GRAPHICS_CHANGED: &str =
    "The game's settings files changed while the game was starting. Press Play again.";
#[cfg(any(target_os = "linux", windows))]
pub(crate) const GRAPHICS_UNWRITABLE: &str =
    "Couldn't write the game's settings files. Check the data folder, then press Play again.";

/// The sentence for a start refused by larp's settings files, or `None` for another file.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn graphics_file_refusal(path: &Path, source: &io::Error) -> Option<String> {
    const FILES: [&str; 8] = [
        "settings.ini",
        "menu_style.ini",
        "controls.ini",
        "settings.ini.new",
        "menu_style.ini.new",
        "controls.ini.new",
        "graphics.json",
        "graphics.json.new",
    ];
    let reason = source.to_string();
    let lower = reason.to_ascii_lowercase();
    let named = path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| FILES.contains(&name));
    let sounds_like = |needle: &str| lower.contains(needle);
    if !named
        && !sounds_like("in the way")
        && !sounds_like("in its place")
        && !sounds_like("is a link")
        && !sounds_like("is a folder")
        && !sounds_like("it is larger than")
        && !sounds_like("it cannot be read")
        && !sounds_like("it cannot be written")
        && !sounds_like("it cannot be made")
        && !sounds_like("it cannot be removed")
        && !sounds_like("it cannot be replaced")
        && !sounds_like("it cannot be synced")
        && !sounds_like("it is not a plain file")
        && !sounds_like("it is not there")
        && !sounds_like("it has no folder")
        && !sounds_like("it changed after the start was planned")
    {
        return None;
    }
    if sounds_like("changed after the start was planned") {
        return Some(GRAPHICS_CHANGED.to_owned());
    }
    if matches!(
        source.kind(),
        std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded
    ) || sounds_like("no space left")
        || sounds_like("not enough space")
        || sounds_like("disk is full")
        || sounds_like("quota exceeded")
    {
        return Some(GRAPHICS_FULL.to_owned());
    }
    if sounds_like("a link")
        || sounds_like("a folder")
        || sounds_like("a file is in the way")
        || sounds_like("in the way")
    {
        return Some(GRAPHICS_IN_THE_WAY.to_owned());
    }
    if sounds_like("larger than") || sounds_like("too large") {
        return Some(GRAPHICS_TOO_LARGE.to_owned());
    }
    if sounds_like("cannot be written")
        || sounds_like("cannot be made")
        || sounds_like("cannot be removed")
        || sounds_like("cannot be replaced")
        || sounds_like("cannot be synced")
        || sounds_like("is not there")
        || sounds_like("has no folder")
    {
        return Some(GRAPHICS_UNWRITABLE.to_owned());
    }
    Some(GRAPHICS_UNREADABLE.to_owned())
}

/// What a screen reader hears for an option of larp's: what it does, then who says it is right;
/// nothing for a row at larp's default with no sentence of its own.
pub(crate) fn setting_tip(key: &str, by: Source, preset: Option<&str>) -> String {
    let source = source(by, preset);
    match super::about::option(key) {
        "" if by == Source::Default => String::new(),
        "" => source,
        about => format!("{about} {source}"),
    }
}

/// The value shown for larp's own default marker.
pub(crate) fn graphics_default_value() -> &'static str {
    "Default"
}

/// What a row's tip says of a build that takes the setting from no place SixStar writes to. The
/// build's own menu may still have it.
// PLACEHOLDER(copy)
pub(crate) fn build_does_not_use(build: &str) -> String {
    format!("SixStar can't set this for {build}.")
}

/// What a row's tip says of a value the build gets in place of the person's.
// PLACEHOLDER(copy)
pub(crate) fn build_uses(build: &str, value: &str) -> String {
    format!("{build} uses {value}.")
}

/// What a row's tip says of a value the build gets as its own default.
// PLACEHOLDER(copy)
pub(crate) fn build_uses_default(build: &str) -> String {
    format!("{build} uses its own default.")
}

/// Beside the heading of each group larp has not tested.
pub(crate) const UNTESTED_BY_LARP: &str = "Untested by larp";

/// The group of the person's own settings of larp's that the table lacks.
pub(crate) const OWN_SETTINGS: &str = "Yours";

/// The row that opens the form for a setting of larp's that isn't on the page, and its tip.
pub(crate) const OTHER_SETTING: &str = "Other setting";
pub(crate) const OTHER_SETTING_TIP: &str = "Adds a larp setting this page doesn't have.";

/// The file a custom setting goes into, as the person picks and reads it.
pub(crate) fn setting_file(destination: Destination) -> &'static str {
    match destination {
        Destination::Picture => "Picture",
        Destination::Untested => "Untested",
        Destination::Layer => "Layer",
        Destination::MenuStyle => "Menu",
        Destination::Controls => "Controls",
    }
}

/// The file an own setting goes into, in the tip on its row's name.
pub(crate) fn custom_setting_file(destination: Destination) -> String {
    format!("In larp's {} settings.", setting_file(destination))
}

/// What a start or the page says of an entry one of the lists still refuses.
pub(crate) fn left_out_fault(fault: &Fault) -> String {
    match fault {
        Fault::Shape(shape) if shape.starts_with("the batch file") => {
            "larp's start can't hold that value as typed.".to_owned()
        }
        Fault::Shape(_) => "larp wouldn't read that back as typed.".to_owned(),
        Fault::Empty { field } => format!("The {field} is empty."),
        Fault::TooLong {
            field,
            length,
            limit,
        } => format!("The {field} has {length} characters, more than {limit}."),
        Fault::Hidden { field } => format!("The {field} has a hidden character. Take it out."),
        Fault::Word {
            field: "setting", ..
        } => "larp's file can't hold that setting name.".to_owned(),
        Fault::Word { field, .. } => format!("That {field} isn't a plain word."),
        Fault::UnknownSetting(name) => {
            format!("SixStar doesn't know the setting \"{}\".", printable(name))
        }
        Fault::Value { name, .. } => format!("The setting {name} doesn't take that value."),
        _ => "That entry can't be used.".to_owned(),
    }
}

/// Why one of the person's own settings on the Graphics page is refused, or left out.
pub(crate) fn setting_left_out(fault: &Fault) -> String {
    match fault {
        Fault::UnknownSetting(_) => {
            "SixStar doesn't know this setting. Turn on Unlisted settings to use it.".to_owned()
        }
        other => left_out_fault(other),
    }
}

/// Why the Graphics page's form refuses a setting of larp's.
pub(crate) fn setting_refused(fault: &Fault) -> String {
    match fault {
        Fault::UnknownSetting(_) => {
            "SixStar doesn't know this setting. Turn on Unlisted settings to add it.".to_owned()
        }
        other => left_out_fault(other),
    }
}

/// Why the form refuses a setting the Graphics page has no row for.
pub(crate) const SETTING_NOT_ON_PAGE: &str = "That setting isn't on the Graphics page.";

/// Under a variable whose value SixStar's own wins over.
#[cfg(target_os = "linux")]
pub(crate) const VARIABLE_TAKEN: &str = "SixStar sets this one itself. Yours isn't used.";

/// Under a variable that goes into larp's settings file.
#[cfg(target_os = "linux")]
pub(crate) const VARIABLE_FILE: &str = "Sets larp's setting in its settings file.";

/// Before the reason of an entry left out of a start.
pub(crate) const LEFT_OUT: &str = "Left out: ";

/// Why a saved variable entry of the Proton page is left out of a start.
#[cfg(target_os = "linux")]
pub(crate) fn variable_left_out(fault: &Fault) -> String {
    match fault {
        Fault::UnknownSetting(_) => "not an allowed variable.".to_owned(),
        other => left_out_fault(other),
    }
}

/// A build label in the Proton picker: `untested` stands behind the name the list would refuse.
pub(crate) fn proton_build_label(name: &str, untested: bool) -> String {
    if untested {
        format!("{name} untested")
    } else {
        name.to_owned()
    }
}

/// The line a copied report holds for the lists switch and what a start let through.
pub(crate) fn report_lists(let_through: &crate::engine::list::LetThrough) -> String {
    format!("off, let through: {let_through}")
}

/// How long ago `then` was. The window has no time zone, so it never names a time of day.
pub(crate) fn ago(then: SystemTime, now: SystemTime) -> String {
    const MINUTE: u64 = 60;
    const HOUR: u64 = 60 * MINUTE;
    const DAY: u64 = 24 * HOUR;
    let seconds = now.duration_since(then).map_or(0, |since| since.as_secs());
    let (count, one, many) = match seconds {
        ..MINUTE => return "Just now".to_owned(),
        MINUTE..HOUR => (seconds / MINUTE, "minute", "minutes"),
        HOUR..DAY => (seconds / HOUR, "hour", "hours"),
        DAY.. => (seconds / DAY, "day", "days"),
    };
    if count == 1 {
        format!("1 {one} ago")
    } else {
        format!("{count} {many} ago")
    }
}

/// A size on the Storage page: "0 B", "512 B", "34 MB", "2.4 GB", never more than there is.
pub(crate) fn storage_size(bytes: u64) -> String {
    storage_size_of(storage_shown(bytes))
}

/// The bytes a row's shown size stands for, in tenths of a byte: whole bytes below a KiB, whole
/// KiB and MiB, and tenths of a GiB above, so that a total of those sizes is counted exactly.
fn storage_shown(bytes: u64) -> u128 {
    const KIB: u64 = 1 << 10;
    const MIB: u64 = 1 << 20;
    const GIB: u64 = 1 << 30;
    if bytes == 0 {
        return 0;
    }
    if bytes < KIB {
        u128::from(bytes) * 10
    } else if bytes < MIB {
        u128::from(bytes / KIB) * u128::from(KIB) * 10
    } else if bytes < GIB {
        u128::from(bytes / MIB) * u128::from(MIB) * 10
    } else {
        let tenths = u128::from(bytes) * 10 / u128::from(GIB);
        tenths * u128::from(GIB)
    }
}

/// Writes tenths of a byte as a size on the Storage page.
fn storage_size_of(tenths_of_byte: u128) -> String {
    const KIB: u128 = 1 << 10;
    const MIB: u128 = 1 << 20;
    const GIB: u128 = 1 << 30;
    if tenths_of_byte == 0 {
        format!("0{NO_BREAK_SPACE}B")
    } else if tenths_of_byte < 10 * KIB {
        format!("{}{NO_BREAK_SPACE}B", tenths_of_byte / 10)
    } else if tenths_of_byte < 10 * MIB {
        format!("{}{NO_BREAK_SPACE}KB", tenths_of_byte / (10 * KIB))
    } else if tenths_of_byte < 10 * GIB {
        format!("{}{NO_BREAK_SPACE}MB", tenths_of_byte / (10 * MIB))
    } else {
        let tenths = tenths_of_byte / GIB;
        format!("{}.{}{NO_BREAK_SPACE}GB", tenths / 10, tenths % 10)
    }
}

/// The total beside the Storage tab's bar: "8.4 GB". It is the sum of the sizes its rows show, so
/// that the rows always add up to it.
pub(crate) fn storage_total(sizes: impl IntoIterator<Item = u64>) -> String {
    storage_size_of(sizes.into_iter().map(storage_shown).sum())
}

/// The name of one part of the data folder on the Storage tab, and the tip that says what it holds.
pub(crate) fn storage_part(part: StorageKind) -> (&'static str, &'static str) {
    match part {
        // A click on it opens the folder of the saves.
        StorageKind::GameData => ("larp and saves", "larp's builds, mods, saves, backups."),
        StorageKind::Proton => ("Proton", "The Proton versions SixStar downloaded."),
        StorageKind::WindowsFolder => ("Windows folder", "The Windows folder Proton made."),
        StorageKind::ShaderCache => ("Shader cache", "The shaders the game compiled."),
        StorageKind::DownloadedUpdates => ("Downloads", "Old and unfinished downloads."),
        StorageKind::Logs => ("Logs", "What the game and the setup wrote down."),
    }
}

/// The tip of the button that clears a part: what comes back by itself.
pub(crate) fn storage_clear_tip(part: StorageClear) -> &'static str {
    match part {
        StorageClear::ShaderCache => "Clear shader cache. Rebuilt next start.",
        StorageClear::DownloadedUpdates => "Clear old downloads. Needed files stay.",
        StorageClear::Logs => "Clear logs. They don't come back.",
    }
}

/// The question before a part is cleared: its title, what goes and what stays with the bytes it
/// frees, and the name a screen reader calls its confirming answer.
pub(crate) fn storage_ask(part: StorageClear, bytes: u64) -> (String, String, String) {
    let size = storage_size(bytes);
    match part {
        StorageClear::ShaderCache => (
            "Clear the shader cache?".to_owned(),
            format!(
                "Frees {size}. The game compiles its shaders again on the next start, for 10 to \
                 30 minutes. Your saves stay."
            ),
            "Clear shader cache".to_owned(),
        ),
        StorageClear::DownloadedUpdates => (
            "Clear the downloads?".to_owned(),
            format!(
                "Frees {size}. Old and unfinished downloads are deleted. What the next start uses \
                 stays."
            ),
            "Clear downloads".to_owned(),
        ),
        StorageClear::Logs => (
            "Clear the logs?".to_owned(),
            "The logs of your games and of the setup are deleted for good. Your play time and \
             saves stay."
                .to_owned(),
            "Clear logs".to_owned(),
        ),
    }
}

/// The line after a clear: how much space it freed.
pub(crate) fn storage_freed(freed: u64) -> String {
    if freed == 0 {
        "Nothing was freed.".to_owned()
    } else {
        format!("Freed {}.", storage_size(freed))
    }
}

/// What the Storage page shows in a row whose part is being cleared.
pub(crate) const STORAGE_CLEARING: &str = "Clearing…";
/// When no file manager answers the Storage row's click.
pub(crate) const STORAGE_OPEN_FAILED: &str = "Couldn't open the folder in the file manager.";
/// Why nothing can be cleared while the game runs.
pub(crate) const STORAGE_WHILE_PLAYING: &str = "Clearing waits until the game ends.";
/// Why nothing can be cleared while SixStar gets a game ready, downloads, or changes a build, a mod
/// or the saves, in this window or another.
pub(crate) const STORAGE_BUSY: &str = "Clearing waits until SixStar finishes its work.";
/// The same while Wine's settings window is open: only the person ends that.
#[cfg(target_os = "linux")]
pub(crate) const STORAGE_WHILE_WINECFG: &str = "Clearing waits until you close winecfg.";
/// Beside Play while a clear holds the data folder.
pub(crate) const STORAGE_CLEARING_PLAY: &str = "Clearing files. Play waits until it finishes.";

/// What a clear could not remove, with whose path it is and why it stayed.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn storage_stayed(path: &Path, why: storage::Reason) -> String {
    let shown = super::view::printable(&path.to_string_lossy());
    format!("Couldn't remove {shown}: {}.", reason_words(why))
}

/// Why an entry stayed, in a person's words.
#[cfg(any(target_os = "linux", windows))]
fn reason_words(why: storage::Reason) -> &'static str {
    match why {
        storage::Reason::Link => "it's a link, so SixStar didn't follow it",
        storage::Reason::NotAFolder => "a file is in its place",
        storage::Reason::NotAFile => "a folder is in its place",
        storage::Reason::UnreadableRecord => "SixStar can't tell what version it is",
        storage::Reason::PermissionDenied => "you don't have permission to remove it",
        storage::Reason::InUse => "another program is using it",
        storage::Reason::Other(kind) => match kind {
            std::io::ErrorKind::PermissionDenied => "you don't have permission to remove it",
            std::io::ErrorKind::NotFound => "it's already gone",
            std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded => {
                "the drive is full"
            }
            std::io::ErrorKind::ReadOnlyFilesystem => "the drive is read-only",
            _ => "the system refused to remove it",
        },
    }
}

/// A system error as it reads after "Couldn't clear {path}: {reason}."
#[cfg(any(target_os = "linux", windows))]
fn io_words(kind: std::io::ErrorKind) -> &'static str {
    use std::io::ErrorKind;
    match kind {
        ErrorKind::PermissionDenied => "permission denied",
        ErrorKind::NotFound => "it's no longer there",
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => "the drive is full",
        ErrorKind::ReadOnlyFilesystem => "the drive is read-only",
        _ => "the system refused it",
    }
}

/// Why a clear did not run.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn storage_clear_problem(error: &storage::Error) -> String {
    match error {
        storage::Error::Cancelled => "Clearing was stopped.".to_owned(),
        storage::Error::Busy => {
            "Couldn't clear: the game or another operation is using the data folder.".to_owned()
        }
        storage::Error::NoList | storage::Error::Usage(_) => "Couldn't clear the downloads: \
            SixStar can't tell which versions a start still uses."
            .to_owned(),
        storage::Error::File { path, source } => format!(
            "Couldn't clear {}: {}.",
            super::view::printable(&path.to_string_lossy()),
            io_words(source.kind())
        ),
    }
}

/// Why the sizes could not be counted.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn storage_measure_problem(error: &storage::Error) -> String {
    match error {
        storage::Error::Cancelled => "Counting was stopped.".to_owned(),
        storage::Error::File { path, source } => format!(
            "Couldn't count {}: {}.",
            super::view::printable(&path.to_string_lossy()),
            io_words(source.kind())
        ),
        _ => "Couldn't count the data folder.".to_owned(),
    }
}

pub(crate) const STEAM_FLATPAK: &str =
    "Flatpak Steam needs permission to start SixStar. Run this, then restart Steam:";
/// Grants Flatpak Steam the permission its shortcut needs.
pub(crate) const STEAM_FLATPAK_COMMAND: &str =
    "flatpak override --user --talk-name=org.freedesktop.Flatpak com.valvesoftware.Steam";
/// Add to Steam cannot name SixStar's own program file.
pub(crate) const STEAM_NO_FILE: &str =
    "Couldn't add SixStar: it couldn't find its own program file. Start SixStar again.";

/// What Add to Steam says after a press: the lines under its button, the Flatpak command when its
/// permission is missing, and whether every Steam account already holds SixStar's entry.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn steam_report(report: &steam::Report) -> (Vec<SteamLine>, String, bool) {
    use crate::engine::steam::{FlatpakGrant, Outcome};
    let mut lines = Vec::new();
    if !report.found {
        lines.push(SteamLine {
            text: "No Steam installation found.".to_owned(),
            error: false,
        });
        return (lines, String::new(), false);
    }
    for folder in &report.folder_failures {
        let shown_root = super::view::printable(&folder.root.to_string_lossy());
        let shown_root = if folder.flatpak {
            format!("{shown_root} (Flatpak)")
        } else {
            shown_root
        };
        lines.push(SteamLine {
            text: format!(
                "Steam folder {shown_root}: {}.",
                steam_problem(&folder.failure)
            ),
            error: true,
        });
    }
    let users = &report.users;
    if users.is_empty() {
        if report.folder_failures.is_empty() {
            lines.push(SteamLine {
                text: "No Steam account found. Sign in to Steam once.".to_owned(),
                error: false,
            });
        }
        return (lines, String::new(), false);
    }
    let settled = report.folder_failures.is_empty()
        && users.iter().all(|user| {
            matches!(
                user.outcome,
                Outcome::Added | Outcome::Corrected | Outcome::AlreadyThere
            )
        });
    let added_any = users
        .iter()
        .any(|user| matches!(user.outcome, Outcome::Added | Outcome::Corrected));
    if users.len() == 1 {
        let outcome = &users[0].outcome;
        let text = match outcome {
            Outcome::Added => Some("Steam shows it after its next start.".to_owned()),
            Outcome::Corrected => Some("Updated. Steam shows it after its next start.".to_owned()),
            // The row's check says it.
            Outcome::AlreadyThere => None,
            Outcome::Failed(failure) => Some(steam_failure(failure)),
        };
        lines.extend(text.map(|text| SteamLine {
            text,
            error: matches!(outcome, Outcome::Failed(_)),
        }));
    } else {
        for user in users {
            let who = if user.flatpak {
                format!("Steam account {} (Flatpak)", user.id)
            } else {
                format!("Steam account {}", user.id)
            };
            lines.push(match &user.outcome {
                Outcome::Added => SteamLine {
                    text: format!("{who}: added."),
                    error: false,
                },
                Outcome::Corrected => SteamLine {
                    text: format!("{who}: updated."),
                    error: false,
                },
                Outcome::AlreadyThere => SteamLine {
                    text: format!("{who}: already there."),
                    error: false,
                },
                Outcome::Failed(failure) => SteamLine {
                    text: format!("{who}: {}", steam_failure_clause(failure)),
                    error: true,
                },
            });
        }
        if added_any {
            lines.push(SteamLine {
                text: "Steam shows it after its next start.".to_owned(),
                error: false,
            });
        }
    }
    let flatpak_got = users.iter().any(|user| {
        user.flatpak
            && matches!(
                user.outcome,
                Outcome::Added | Outcome::Corrected | Outcome::AlreadyThere
            )
    });
    let command = if report.flatpak_grant == FlatpakGrant::Missing && flatpak_got {
        lines.push(SteamLine {
            text: STEAM_FLATPAK.to_owned(),
            error: true,
        });
        STEAM_FLATPAK_COMMAND.to_owned()
    } else {
        String::new()
    };
    (lines, command, settled)
}

/// Why nothing was added for the one account there is.
#[cfg(any(target_os = "linux", windows))]
fn steam_failure(failure: &steam::Failure) -> String {
    use crate::engine::steam::Failure;
    match failure {
        Failure::SteamRunning => "Steam is running. Close it, then try again.".to_owned(),
        Failure::SteamUnknown { .. } => {
            "Couldn't tell whether Steam is running, so nothing was added.".to_owned()
        }
        Failure::Changed(_) => {
            format!("Can't add SixStar: {}. Try again.", steam_problem(failure))
        }
        other => format!("Can't add SixStar: {}.", steam_problem(other)),
    }
}

/// One account's failure after "Steam account {id}: ".
#[cfg(any(target_os = "linux", windows))]
fn steam_failure_clause(failure: &steam::Failure) -> String {
    use crate::engine::steam::Failure;
    match failure {
        Failure::SteamRunning => {
            "not changed: Steam is running. Close it, then try again.".to_owned()
        }
        Failure::SteamUnknown { .. } => {
            "not changed: couldn't tell whether Steam is running.".to_owned()
        }
        Failure::Changed(_) => format!("not changed: {}. Try again.", steam_problem(failure)),
        other => format!("not changed: {}.", steam_problem(other)),
    }
}

/// Why a shortcuts file could not be read or written, naming its path.
#[cfg(any(target_os = "linux", windows))]
fn steam_problem(failure: &steam::Failure) -> String {
    use crate::engine::steam::Failure;
    let shown = |path: &Path| super::view::printable(&path.to_string_lossy());
    match failure {
        Failure::NotShortcuts(path) => {
            format!(
                "{} isn't a Steam shortcuts file, so it was left as it was",
                shown(path)
            )
        }
        Failure::TooLarge(path) => {
            format!(
                "{} is too large for SixStar to change, so it was left as it was",
                shown(path)
            )
        }
        Failure::Read { path, .. } => format!("couldn't read {}", shown(path)),
        Failure::Write { path, .. } => format!("couldn't write {}", shown(path)),
        Failure::Changed(path) => format!("another program just changed {}", shown(path)),
        Failure::Unsafe(path) => {
            format!(
                "{} is a link or an unsafe entry, so it was left alone",
                shown(path)
            )
        }
        Failure::NotUtf8(path) => format!("{} can't hold SixStar's shortcut", shown(path)),
        Failure::ReadBack(path) => format!("{} didn't read back as it was written", shown(path)),
        Failure::SteamRunning | Failure::SteamUnknown { .. } => {
            unreachable!("the running state has its own sentence")
        }
    }
}

// Run history: Play's strip, the Logs page's sessions and the report's save line.

/// The tip of all play time, which stands beside it.
pub(crate) fn last_played(last: SystemTime, now: SystemTime) -> String {
    format!("Time played in all. Last played {}.", ago_lower(last, now))
}

/// How long ago `then` was, with its first letter in small letters for the middle of a sentence.
fn ago_lower(then: SystemTime, now: SystemTime) -> String {
    let ago = ago(then, now);
    let mut letters = ago.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_lowercase().chain(letters).collect()
    })
}

/// How a recorded run ended, in a word or two, as its row on the Logs page says it.
pub(crate) fn history_ending(ending: history::Ending) -> &'static str {
    match ending {
        history::Ending::Running => "Running",
        history::Ending::ByItself => "Closed",
        history::Ending::Stopped => "Stopped",
        history::Ending::Crashed => "Crashed",
        // The launcher stopped writing before the run ended.
        history::Ending::CutOff => "Cut off",
    }
}

/// A game row's first line: when it was played and how it ended.
pub(crate) fn game_when(
    started: SystemTime,
    ending: Option<history::Ending>,
    now: SystemTime,
) -> String {
    match ending {
        Some(ending) => format!("{} - {}", ago(started, now), history_ending(ending)),
        None => ago(started, now),
    }
}

/// A game row's second line: its build with its version, its preset, and how long it ran.
pub(crate) fn game_details(
    build: &str,
    version: &str,
    preset: Option<&str>,
    length: Option<u64>,
) -> String {
    if build.is_empty() {
        return String::new();
    }
    let mut parts = vec![format!("{build} {version}")];
    if let Some(preset) = preset {
        parts.push(preset.to_owned());
    }
    if let Some(length) = length {
        parts.push(watch::play_time(length));
    }
    parts.join(" - ")
}

/// What a screen reader calls one game row on the Logs page.
pub(crate) fn game_name(
    when: &str,
    details: &str,
    average: Option<&str>,
    lowest: Option<&str>,
    memory: Option<&str>,
) -> String {
    let mut parts = Vec::new();
    for part in [when, details] {
        if !part.is_empty() {
            parts.push(part.to_owned());
        }
    }
    if let Some(average) = average {
        parts.push(format!("average {average} FPS"));
    }
    if let Some(lowest) = lowest {
        parts.push(format!("lowest {lowest} FPS"));
    }
    if let Some(memory) = memory {
        parts.push(format!("video memory {memory}"));
    }
    parts.join(", ")
}

/// A comparison group's build with its version and its preset.
pub(crate) fn group_title(build: &str, version: &str, preset: Option<&str>) -> String {
    match preset {
        Some(preset) => format!("{build} {version} - {preset}"),
        None => format!("{build} {version}"),
    }
}

/// A comparison group's count of sessions.
pub(crate) fn group_count(count: usize) -> String {
    let sessions = if count == 1 { "session" } else { "sessions" };
    format!("{count} {sessions}")
}

/// What a screen reader calls one group of the comparison: all that its row shows.
pub(crate) fn group_name(
    title: &str,
    count: usize,
    highest: &str,
    lowest: &str,
    lines: &[String],
) -> String {
    let figures = format!(
        "{title}, {}, highest average {highest} FPS, lowest average {lowest} FPS",
        group_count(count)
    );
    let mut parts = vec![figures.as_str()];
    parts.extend(lines.iter().map(String::as_str));
    parts.join(". ")
}

/// How far a group's average stands from that of `other`, under the group's own title: their ranges
/// do not overlap.
pub(crate) fn group_apart(faster: bool, other: &str, gap: &str, own: &str, theirs: &str) -> String {
    let faster = if faster { "faster" } else { "slower" };
    format!("{gap} FPS {faster} than {other} ({own} against {theirs})")
}

/// The same where the runs spread too much to tell the two groups apart.
pub(crate) fn group_spread(other: &str) -> String {
    format!("No clear difference from {other}")
}

/// The same where one of the two has fewer than three sessions.
pub(crate) fn group_too_few(other: &str) -> String {
    format!("Too few sessions to compare with {other}")
}

/// Where a saved report lies, with the home part of its path shown as `~`.
pub(crate) fn report_saved(path: &Path, home: Option<&Path>) -> String {
    format!("Report saved to {}.", shown_path(path, home))
}

/// The question whether a save replaces the file at `path`: its title and its text.
pub(crate) fn replace_question(path: &Path, home: Option<&Path>) -> (String, String) {
    let name = path.file_name().unwrap_or(path.as_os_str());
    let title = format!("Replace {}?", shown_path(Path::new(name), None));
    let text = match path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
    {
        Some(folder) => format!("The one in {} is lost for good.", shown_path(folder, home)),
        None => "The one there now is lost for good.".to_owned(),
    };
    (title, text)
}

/// Why a report could not be saved.
pub(crate) fn report_failed(error: &io::Error) -> String {
    match error.kind() {
        std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded => {
            "The drive is full, so the report wasn't saved. Free some space and try again."
                .to_owned()
        }
        std::io::ErrorKind::IsADirectory | std::io::ErrorKind::InvalidInput => {
            "That place isn't a file. Choose another one.".to_owned()
        }
        _ => "Couldn't save the report there. Check the folder and try again.".to_owned(),
    }
}

/// The reason a row of the move-in list cannot be taken.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn move_in_gray(gray: crate::engine::move_in::Gray) -> &'static str {
    use crate::engine::move_in::Gray;
    match gray {
        // PLACEHOLDER(copy)
        Gray::TooLarge => "Larger than the Saves page takes.",
        // PLACEHOLDER(copy)
        Gray::Link => "A link lies below saves.",
        // PLACEHOLDER(copy)
        Gray::OtherTitle => "A save for another title.",
        // PLACEHOLDER(copy)
        Gray::OtherPlayer => "A save for another player folder.",
        // PLACEHOLDER(copy)
        Gray::NoStorage => "No storage folder, so the game would begin anew.",
        // PLACEHOLDER(copy)
        Gray::NoStorySlot => "No story slot in this save.",
        // PLACEHOLDER(copy)
        Gray::Held => "SixStar has this mod already.",
        // PLACEHOLDER(copy)
        Gray::Unreadable => "It can't be read.",
    }
}

// PLACEHOLDER(copy)
#[cfg(any(target_os = "linux", windows))]
pub(crate) const MOVE_IN_NO_GAME: &str = "Pick your game first, then SixStar can bring it over.";
// PLACEHOLDER(copy)
pub(crate) const MOVE_IN_NOTHING: &str = "Nothing found. Choose the folder of the other port.";
// PLACEHOLDER(copy)
#[cfg(any(target_os = "linux", windows))]
pub(crate) const MOVE_IN_LOOKING: &str = "Looking at the other ports…";
// PLACEHOLDER(copy)
#[cfg(any(target_os = "linux", windows))]
pub(crate) const MOVE_IN_CUT: &str =
    "SixStar stopped looking after 3 seconds. Something may be missing.";
/// The warning that stands before a single added mod today, made one for all the list's mods.
// PLACEHOLDER(copy)
#[cfg(target_os = "linux")]
pub(crate) const MOVE_IN_MOD_WARNING: &str = "SixStar doesn't check local mods. This code runs with \
the game's access and could damage your files.";
// PLACEHOLDER(copy)
#[cfg(windows)]
pub(crate) const MOVE_IN_MOD_WARNING: &str =
    "There is no sandbox on Windows. Mods can read and change all your files.";
// PLACEHOLDER(copy)
#[cfg(any(target_os = "linux", windows))]
pub(crate) const MOVE_IN_OTHER_TITLE: &str = "A save for another title.";
// PLACEHOLDER(copy)
#[cfg(any(target_os = "linux", windows))]
pub(crate) const MOVE_IN_COPYING: &str = "Copying…";
// PLACEHOLDER(copy)
#[cfg(any(target_os = "linux", windows))]
pub(crate) const MOVE_IN_CHECKING: &str = "Checking…";
// PLACEHOLDER(copy)
#[cfg(any(target_os = "linux", windows))]
pub(crate) const MOVE_IN_CANCELLED: &str = "Cancelled.";
// PLACEHOLDER(copy)
#[cfg(any(target_os = "linux", windows))]
pub(crate) const MOVE_IN_NOTHING_CAME: &str = "Brought over nothing.";

// PLACEHOLDER(copy)
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn move_in_close_source(source: &str) -> String {
    format!("Close {source} first, then try again.")
}

// PLACEHOLDER(copy)
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn move_in_on_page(source: &str, kept: bool) -> String {
    if kept {
        format!("Your progress in SixStar stays. The save from {source} is on the Saves page.")
    } else {
        format!("The save from {source} is on the Saves page.")
    }
}

/// What an install says when the data folder lacks room for what is to come.
pub(crate) fn too_little_space(needed: u64, missing: u64) -> String {
    format!(
        "{} free space is required. Free at least {}, or choose a different data folder in \
         Settings.",
        size(needed, Round::Up),
        size(missing, Round::Up)
    )
}

// PLACEHOLDER(copy)
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn move_in_refused(count: usize) -> String {
    if count == 1 {
        "1 setting couldn't be used.".to_owned()
    } else {
        format!("{count} settings couldn't be used.")
    }
}

// PLACEHOLDER(copy)
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn move_in_left_out(count: usize) -> String {
    match count {
        1 => "1 file was left out.".to_owned(),
        count => format!("{count} files were left out."),
    }
}

/// The move-in card's two lines: the source and how many others, then what it holds.
// PLACEHOLDER(copy): Found <source>, Found <source> and <n> more; <what> · <what>.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn move_in_found(list: &List, now: SystemTime) -> (String, String) {
    let holding = list.holding();
    let Some(&first) = holding.first() else {
        return (String::new(), String::new());
    };
    let mut parts: Vec<String> = Vec::new();
    let saves: Vec<&SaveRow> = list
        .saves
        .iter()
        .filter(|row| row.place == first && row.gray.is_none())
        .collect();
    let count = saves.len();
    match (count, saves.iter().filter_map(|row| row.seconds).max()) {
        (0, _) => {}
        (1, Some(seconds)) => parts.push(format!(
            "save from {}",
            ago(
                SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(seconds),
                now
            )
            .to_lowercase()
        )),
        (_, Some(seconds)) => parts.push(format!(
            "{count} saves from {}",
            ago(
                SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(seconds),
                now
            )
            .to_lowercase()
        )),
        (1, None) => parts.push("save".to_owned()),
        (_, None) => parts.push(format!("{count} saves")),
    }
    let mods = list
        .mods
        .iter()
        .filter(|row| row.place == first && row.gray.is_none())
        .count();
    if mods > 0 {
        parts.push(if mods == 1 {
            "1 mod".to_owned()
        } else {
            format!("{mods} mods")
        });
    }
    if list.game.as_ref().is_some_and(|row| row.place == first) {
        parts.push("game folder".to_owned());
    }
    if list
        .settings
        .as_ref()
        .is_some_and(|row| row.place == Some(first))
    {
        parts.push("settings".to_owned());
    }
    let name = &list.places[first].name;
    let line = if holding.len() > 1 {
        format!("Found {name} and {} more", holding.len() - 1)
    } else {
        format!("Found {name}")
    };
    let mut summary = parts.join(" · ");
    if let Some(first) = summary.chars().next() {
        let upper: String = first.to_uppercase().collect();
        summary.replace_range(..first.len_utf8(), &upper);
    }
    let summary = if list.cut {
        MOVE_IN_CUT.to_owned()
    } else {
        summary
    };
    (line, summary)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::path::PathBuf;
    use std::time::Duration;

    use super::*;
    use crate::engine::find::Refused;
    use crate::engine::hardware::OldDriver;

    const GIB: u64 = 1 << 30;

    fn known(extra: &[PathBuf]) -> Known<'_> {
        Known {
            home: Some(Path::new("/home/person")),
            data_folder: Path::new("/home/person/.local/share/sixstar"),
            extra,
            report: None,
        }
    }

    fn fetched(source: FetchError) -> SetupError {
        SetupError::Fetch {
            part: setup::Part::Proton,
            version: "GE-Proton11-17".to_owned(),
            source,
        }
    }

    fn address() -> String {
        "https://github.com/maker/proton/releases/download/x.tar.gz".to_owned()
    }

    /// Whoever reads the switches learns what the game reaches: none says that the sandbox keeps
    /// something from a game it does not hold, or that a switch keeps what this game still has.
    #[test]
    fn the_switches_promise_only_what_holds_for_the_game_there_is() {
        let folder = Path::new("/home/person/mods");
        let given = |sandbox_off: bool, reaches: bool| {
            let allowed = reaches.then_some(Access::Microphone);
            Some(Given {
                sandbox_off,
                allowed: allowed.into_iter().collect(),
                extra: [(folder.to_owned(), reaches)].into(),
            })
        };
        // The microphone is off and the folder read-only throughout: the sandbox's switch, the
        // game under way, whether the sandbox holds, and whether those two do.
        let cases = [
            (false, None, true, true),
            (true, None, false, false),
            (false, given(false, false), true, true),
            (false, given(true, false), false, false),
            (false, given(false, true), true, false),
            (true, given(false, false), false, false),
        ];
        for (off, given, sandbox_holds, switches_hold) in cases {
            let mut screen = crate::ui::Screen::default();
            screen.more.advanced.sandbox_off = off;
            screen.given = given;
            let game = screen.given.as_ref();
            assert_eq!(
                [
                    sandbox_line(screen.fence()).is_empty(),
                    sandbox_tip(screen.fence()).starts_with("The game sees only"),
                    access_tip(Access::Microphone, false, off, game).starts_with("The game can't"),
                    folder_tip(folder, false, off, game).starts_with("The game can read"),
                ],
                [sandbox_holds, sandbox_holds, switches_hold, switches_hold],
                "sandbox off: {off}, the game: {game:?}"
            );
        }
    }

    /// G7 to G20, P1, R19, B1 to B11 and X1, each as `window-sentences.md` gives it.
    #[test]
    fn every_setup_that_did_not_finish_has_its_sentence() {
        let cases = [
            (SetupError::Cancelled, "Stopped. Press Play to resume."),
            (
                fetched(FetchError::Busy {
                    name: "proton".to_owned(),
                    version: "GE-Proton11-17".to_owned(),
                }),
                "Another SixStar window is getting Proton GE-Proton11-17.",
            ),
            (
                fetched(FetchError::NoConnection {
                    address: address(),
                    detail: String::new(),
                }),
                "github.com is unreachable. Check your network.",
            ),
            (
                fetched(FetchError::Cut {
                    address: address(),
                    received: 300 << 20,
                    size: 571 << 20,
                    detail: String::new(),
                }),
                "The Proton download stopped at 300\u{a0}MB of 571\u{a0}MB. Press Play to resume.",
            ),
            (
                fetched(FetchError::Status {
                    address: address(),
                    status: 503,
                }),
                "github.com is busy and not sending Proton. Try again in a few minutes.",
            ),
            (
                fetched(FetchError::Status {
                    address: address(),
                    status: 404,
                }),
                "github.com no longer offers Proton GE-Proton11-17. Check for updates in \
                 Settings.",
            ),
            (
                fetched(FetchError::WrongSize {
                    address: address(),
                    expected: 1,
                    found: Some(2),
                }),
                "github.com sent Proton with the wrong size, so it wasn't used. Try again later.",
            ),
            (
                fetched(FetchError::WrongSha256 {
                    address: address(),
                    expected: crate::engine::fetch::Sha256::from([0; 32]),
                    found: crate::engine::fetch::Sha256::from([1; 32]),
                }),
                "The Proton download is corrupted.",
            ),
            (
                fetched(FetchError::NoSpace {
                    path: PathBuf::from("/data"),
                    missing: 2 * GIB + GIB / 2,
                }),
                "Not enough space for Proton. Free at least 2.5\u{a0}GB, or choose a different \
                 data folder in Settings.",
            ),
            (
                fetched(FetchError::DiskFull {
                    path: PathBuf::from("/data"),
                }),
                "The drive filled up while getting Proton. Free some space, then press Play to \
                 resume.",
            ),
            (
                fetched(FetchError::Archive {
                    name: "proton".to_owned(),
                    version: "GE-Proton11-17".to_owned(),
                    reason: crate::engine::fetch::ArchiveError::Empty,
                }),
                "Can't unpack Proton GE-Proton11-17. Check for updates in Settings, and send \
                 a report if it keeps happening.",
            ),
            (
                fetched(FetchError::File {
                    path: PathBuf::from("/data"),
                    source: std::io::ErrorKind::PermissionDenied.into(),
                }),
                "Can't write to the data folder. Choose a different one in Settings.",
            ),
            (
                SetupError::Offline {
                    missing: 919_731_090,
                    source: FetchError::NoConnection {
                        address: address(),
                        detail: String::new(),
                    },
                },
                "You're offline. The game needs a 878\u{a0}MB download first.",
            ),
            (
                SetupError::ProtonFailed {
                    log: PathBuf::from("/data/logs/sixstar-setup.log"),
                    status: Some(1),
                    last_lines: Vec::new(),
                },
                "Proton didn't start. Open Logs to see why, or pick a different Proton in \
                 Settings.",
            ),
            (
                SetupError::OtherRuntime {
                    proton: PathBuf::from(
                        "/home/person/.steam/root/compatibilitytools.d/GE-Proton9-20",
                    ),
                    appid: None,
                },
                "GE-Proton 9-20 needs an unsupported older runtime. Pick GE-Proton 11 or newer.",
            ),
            (
                SetupError::ProtonGone {
                    path: PathBuf::from(
                        "/home/person/.steam/root/compatibilitytools.d/GE-Proton11-3",
                    ),
                },
                "GE-Proton11-3 not found. Pick another version.",
            ),
            (
                SetupError::Sandbox(sandbox::Error::Setup {
                    message: String::new(),
                }),
                "Couldn't set up the sandbox, so the game wasn't started. Open Logs to see why.",
            ),
            (SetupError::NoPython { found: None }, FAULT),
            (
                SetupError::DiskFull {
                    path: PathBuf::from("/data"),
                },
                FAULT,
            ),
        ];
        for (error, sentence) in cases {
            assert_eq!(setup_error(&error, &known(&[])), sentence, "{error:?}");
        }
    }

    /// J1 to J8.
    #[test]
    fn every_join_that_did_not_finish_has_its_sentence() {
        let game = Path::new("/mnt/games/game");
        let joined = PathBuf::from("/home/person/.local/share/sixstar/game/joined");
        let cases = [
            (
                JoinError::Refused(Refused {
                    path: joined.clone(),
                    character: Character::Percent,
                }),
                "Can't pass a data folder path with a percent sign to larp. Choose a different \
                 data folder in Settings."
                    .to_owned(),
            ),
            (
                JoinError::Original(Stop::Missing(game.to_owned())),
                "Game folder not found.".to_owned(),
            ),
            (
                JoinError::Original(Stop::Missing(game.join("game.exe"))),
                "Game exe not found.".to_owned(),
            ),
            (
                JoinError::Original(Stop::ExeIsEmpty(game.join("game.exe"))),
                "The game exe is empty.".to_owned(),
            ),
            (
                JoinError::Original(Stop::Unreadable {
                    path: game.to_owned(),
                    kind: std::io::ErrorKind::PermissionDenied,
                }),
                "No permission to read the game folder.".to_owned(),
            ),
            (
                JoinError::Original(Stop::Unreadable {
                    path: game.to_owned(),
                    kind: std::io::ErrorKind::Other,
                }),
                "Can't read the game folder.".to_owned(),
            ),
            (
                JoinError::NoConfig(game.to_owned()),
                "The game folder is empty.".to_owned(),
            ),
            (
                JoinError::ExeName("a/b".to_owned()),
                "The game's config file names an unusable exe. Copy the game folder again."
                    .to_owned(),
            ),
            (
                JoinError::Overlap {
                    folder: joined.clone(),
                    original: game.to_owned(),
                },
                GAME_IN_DATA_FOLDER.to_owned(),
            ),
            (
                JoinError::NotAFolder(joined.clone()),
                "Unknown files in ~/.local/share/sixstar/game are in the way. Move them out."
                    .to_owned(),
            ),
            (
                JoinError::InTheWay(vec![joined.join("a"), joined.join("b/c")]),
                "Unknown files in ~/.local/share/sixstar/game/joined are in the way. Move them \
                 out."
                    .to_owned(),
            ),
            (
                JoinError::CrossDrive {
                    folder: joined.clone(),
                    original: game.to_owned(),
                },
                "SixStar's data folder is on another drive than the game's \
                 files. Move the data folder to the game's drive in Storage, or turn on \
                 Developer Mode."
                    .to_owned(),
            ),
            (
                JoinError::Symlink(joined.clone()),
                "Windows won't let SixStar link the game's files without \
                 Developer Mode or administrator rights. Turn on Developer Mode, then press Play."
                    .to_owned(),
            ),
            (
                JoinError::Unusable {
                    path: joined.clone(),
                    kind: std::io::ErrorKind::StorageFull,
                },
                "The data folder's drive is full.".to_owned(),
            ),
            (
                JoinError::Unusable {
                    path: joined,
                    kind: std::io::ErrorKind::PermissionDenied,
                },
                DATA_FOLDER_UNWRITABLE.to_owned(),
            ),
        ];
        for (error, sentence) in cases {
            assert_eq!(join_error(&error, game, &known(&[])), sentence, "{error:?}");
        }
    }

    /// MW-13 on Linux: a missing mod file or helper names no antivirus line in the window or in
    /// the engine's own text, which `--play` prints.
    #[test]
    fn a_missing_mod_file_or_helper_names_no_antivirus_line_on_linux() {
        let missing = crate::engine::mods::Error::Missing {
            name: "Lamp".to_owned(),
            file: "lamp.asi".to_owned(),
        };
        assert_eq!(
            mod_error(&missing),
            "Lamp is missing its file lamp.asi. Turn it off, or remove it and add it again."
        );
        assert!(!missing.to_string().contains("antivirus"));
        let helper = crate::engine::mods::Error::Helper {
            name: "Shared hook".to_owned(),
        };
        assert_eq!(
            mod_error(&helper),
            "Shared hook was changed or removed. Remove a mod that needs it, then install that \
             mod again."
        );
        assert!(!helper.to_string().contains("antivirus"));
    }

    /// The line about the mods larp loads from another folder names one mod or more.
    #[test]
    fn the_other_mods_line_names_one_mod_or_more() {
        assert_eq!(other_mods(1), "larp also loads 1 mod from another folder.");
        assert_eq!(other_mods(2), "larp also loads 2 mods from another folder.");
    }

    #[test]
    fn a_place_of_the_mods_is_shown_from_the_data_folder_and_cannot_change_the_line() {
        for (path, shown) in [
            (
                "/home/person/data/tools/.mods/current/active/foo.log",
                r#""tools/.mods/current/active/foo.log""#,
            ),
            (
                "/mnt/far/.setup/larp/v1/bin/mods",
                r#""tools/.setup/larp/v1/bin/mods""#,
            ),
            (
                "/mnt/far/.mods/a\u{202e}\nb",
                r#""tools/.mods/a\u{202e}\nb""#,
            ),
            ("/mnt/hop", r#""/mnt/hop""#),
        ] {
            assert_eq!(mod_place(Path::new(path)), shown);
        }
    }

    /// R15, B1, B2, B3 to B7 through the Folders page's line, B8 to B11, A1 to A4, C12, J1, S3,
    /// D12 and X1 for the rest of the start.
    #[test]
    fn every_start_that_did_not_happen_has_its_sentence() {
        let extra = [PathBuf::from("/mnt/films")];
        let known = known(&extra);
        let sound = |error| launch::StartError::Sound(error);
        let sandboxed = |error| launch::StartError::Sandbox(error);
        let cases = [
            (
                launch::StartError::AlreadyRunning,
                ALREADY_RUNNING.to_owned(),
            ),
            (
                sandboxed(sandbox::Error::BubblewrapMissing),
                "The sandbox needs bubblewrap. Install it and retry.".to_owned(),
            ),
            (
                sandboxed(sandbox::Error::NamespacesForbidden {
                    message: String::new(),
                }),
                "Your system blocks user namespaces for the sandbox. Allow them for bubblewrap."
                    .to_owned(),
            ),
            (
                sandboxed(sandbox::Error::Missing(extra[0].clone())),
                EXTRA_FOLDER_TO_FIX.to_owned(),
            ),
            (
                sandboxed(sandbox::Error::Colon(extra[0].clone())),
                "/mnt/films holds a colon. Choose a different folder.".to_owned(),
            ),
            (
                sandboxed(sandbox::Error::Missing(PathBuf::from("/data/tools"))),
                FAULT.to_owned(),
            ),
            (
                sandboxed(sandbox::Error::Variable("LD_PRELOAD".into())),
                "LD_PRELOAD isn't on the allowed list. Unlisted settings in Settings, Proton \
                 lifts that."
                    .to_owned(),
            ),
            (
                sandboxed(sandbox::Error::NoWaylandSocket(PathBuf::from(
                    "/run/wayland-0",
                ))),
                "Can't connect to your Wayland session. Log out and back in.".to_owned(),
            ),
            (
                sandboxed(sandbox::Error::Protected {
                    folder: extra[0].clone(),
                    protected: PathBuf::from("/home/person"),
                }),
                EXTRA_FOLDER_TO_FIX.to_owned(),
            ),
            (
                sandboxed(sandbox::Error::Protected {
                    folder: PathBuf::from("/etc"),
                    protected: PathBuf::from("/etc"),
                }),
                FAULT.to_owned(),
            ),
            (
                sandboxed(sandbox::Error::Overlap {
                    folder: extra[0].clone(),
                    other: PathBuf::from("/data/tools"),
                }),
                EXTRA_FOLDER_TO_FIX.to_owned(),
            ),
            (
                sandboxed(sandbox::Error::Overlap {
                    folder: PathBuf::from("/usr"),
                    other: PathBuf::from("/etc"),
                }),
                FAULT.to_owned(),
            ),
            (
                sandboxed(sandbox::Error::Start(std::io::ErrorKind::Other.into())),
                "The sandbox failed to start, so the game wasn't started. Open Logs to see why."
                    .to_owned(),
            ),
            (
                sound(audio::Error::Missing(audio::Program::PipeWire)),
                "Game sound needs pipewire. Install it and retry.".to_owned(),
            ),
            (
                sound(audio::Error::Ended),
                "The sandbox closed before game sound was ready, so the game wasn't started."
                    .to_owned(),
            ),
            (
                sound(audio::Error::NoAnswer),
                "Game sound didn't respond in time, so the game wasn't started.".to_owned(),
            ),
            (
                sound(audio::Error::Setup(std::io::ErrorKind::Other.into())),
                "Game sound failed to start, so the game wasn't started. Open Logs if it keeps \
                 failing."
                    .to_owned(),
            ),
            (
                launch::StartError::Start(std::io::ErrorKind::NotFound.into()),
                FAULT.to_owned(),
            ),
        ];
        for (error, sentence) in cases {
            assert_eq!(game_error(&error, &known), sentence, "{error:?}");
        }
        let data = |error: crate::engine::state::DataFolderError| {
            start_error(
                &StartError::DataFolder(error),
                Some(Path::new("/home/person")),
            )
        };
        assert_eq!(
            data(crate::engine::state::DataFolderError::InsideGameExe {
                data: PathBuf::from("/games/game.exe/data"),
                exe: PathBuf::from("/games/game.exe"),
            }),
            FAULT
        );
        assert_eq!(
            data(crate::engine::state::DataFolderError::IsGameFolder {
                path: PathBuf::from("/games/game"),
            }),
            "The data folder can't be in or around the game folder. Choose a different one in \
             Settings."
        );
        assert_eq!(
            data(crate::engine::state::DataFolderError::Colon {
                path: PathBuf::from("/mnt/a:b"),
            }),
            "/mnt/a:b holds a colon. Choose a different folder."
        );
        assert_eq!(
            extra_folder(
                &sandbox::Error::Colon(PathBuf::from("/mnt/a:b")),
                Path::new("/home/person"),
                Path::new("/home/person/.config/sixstar"),
            ),
            "/mnt/a:b holds a colon. Choose a different folder."
        );
        assert_eq!(character(Character::Colon), "a colon");
        assert_eq!(
            stop(
                &Stop::Refused(Refused {
                    path: PathBuf::from("/mnt/disk:1/shots"),
                    character: Character::Colon,
                }),
                Which::Folder
            ),
            Some(
                "/mnt/disk:1/shots holds a colon. Rename it, or move the game somewhere else."
                    .to_owned()
            )
        );
        assert_eq!(
            stop(&Stop::IsSixStar(PathBuf::from("/opt/sixstar")), Which::Exe),
            Some("This is SixStar itself. Choose the game's program.".to_owned())
        );
        assert_eq!(
            refused_proton(
                &SetupError::Colon {
                    path: PathBuf::from("/mnt/disk:1/GE-Proton11-17"),
                },
                "GE-Proton11-17",
            ),
            Some(
                "/mnt/disk:1/GE-Proton11-17 holds a colon. Move it, or pick another Proton."
                    .to_owned()
            )
        );
        assert_eq!(
            data_folder_character(Character::Colon),
            "Can't pass a data folder path with a colon to larp. Choose a different data folder in \
             Settings."
        );
        assert_eq!(
            plan_error(&launch::PlanError::NoWaylandSession, &known),
            "The sandbox needs a Wayland session. Log in to one, or turn the sandbox off in \
             Settings > Proton."
        );
        assert_eq!(
            plan_error(
                &launch::PlanError::Refused(Refused {
                    path: PathBuf::from("/mnt/games/100% game"),
                    character: Character::Percent,
                }),
                &known
            ),
            "Can't pass a path with a percent sign to larp. Rename that folder, or move the game \
             somewhere else."
        );
        assert_eq!(
            plan_error(
                &launch::PlanError::Colon {
                    path: extra[0].clone(),
                },
                &known
            ),
            "/mnt/films holds a colon. Choose a different folder."
        );
        assert_eq!(
            plan_error(
                &launch::PlanError::Colon {
                    path: PathBuf::from("/mnt/games/a:b/game.exe"),
                },
                &known
            ),
            "/mnt/games/a:b/game.exe holds a colon. Rename it, or move the game somewhere else."
        );
        assert_eq!(
            log_error(&LogError::File {
                path: PathBuf::from("/data/logs/sixstar-run-000001.log"),
                source: std::io::ErrorKind::StorageFull.into(),
            }),
            "Can't write the game's log. Free some space, or choose a different data folder in \
             Settings."
        );
        assert_eq!(
            files_error(&setup::FilesError::NoLarpForCard, Some(Maker::Intel)),
            "No larp release for Intel cards on this system yet."
        );
        assert_eq!(
            files_error(&setup::FilesError::NoRuntime, Some(Maker::Amd)),
            FAULT
        );
    }

    /// G0, R18 and R21.
    #[test]
    fn the_first_start_a_reset_and_a_withheld_switch_say_their_sentences() {
        assert_eq!(
            [
                amount_of(327_155_712, 796_917_760),
                amount_of(512 * MIB, 3 * GIB),
                amount_of(3 * GIB, 3 * GIB),
            ],
            [
                "312 of 760\u{a0}MB",
                "512\u{a0}MB of 3.0\u{a0}GB",
                "3.0 of 3.0\u{a0}GB"
            ]
        );
        assert_eq!(
            [running_for(7), running_for(247), running_for(3734)],
            ["0:07", "4:07", "1:02:14"]
        );
        assert_eq!(
            [count(7), count(999), count(12_480)],
            ["7", "999", "12,480"]
        );
        assert_eq!(
            [Some(61), Some(30), None]
                .map(|seconds| time_to_game(seconds.map(Duration::from_secs))),
            [
                "~2 min to download, then 10 to 30 min for shaders.",
                "~1 min to download, then 10 to 30 min for shaders.",
                "Then 10 to 30 min for shaders.",
            ]
        );
        assert_eq!(
            reset_done(&[setup::Kept::Saves]),
            "Windows folder reset. Kept: saves."
        );
        assert_eq!(
            withheld(launch::Switch::Network),
            "Can't give the game the network in this version yet."
        );
        assert_eq!(
            [
                share_percent(0, 0),
                share_percent(41, 100),
                share_percent(99, 100)
            ],
            [0, 41, 99]
        );
        assert_eq!(share_percent(100, 100), 100);
    }

    /// SB4-a and SB4-c: why the watch stopped the game, and that it ran without controllers.
    #[test]
    fn the_watch_stop_and_the_unwatched_pads_have_their_sentences() {
        assert_eq!(
            [
                breach(&sandbox::Breach::Taken {
                    node: PathBuf::from("/dev/input/event20"),
                }),
                breach(&sandbox::Breach::Lost),
            ],
            [
                "The game was stopped because a keyboard, mouse or other new \
                 device took a controller's place.",
                "The game was stopped because its controllers could no longer be \
                 watched.",
            ]
        );
        assert_eq!(
            PADS_UNWATCHED,
            "The game started without controllers because they couldn't be \
             watched."
        );
    }

    #[test]
    fn a_start_is_told_by_how_long_ago_it_was() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(10_000_000);
        let ago = |seconds| {
            let then = now
                .checked_sub(Duration::from_secs(seconds))
                .expect("a time after 1970");
            ago(then, now)
        };
        assert_eq!(
            [
                0, 59, 60, 119, 120, 3599, 3600, 7199, 7200, 86_399, 86_400, 172_800
            ]
            .map(ago),
            [
                "Just now",
                "Just now",
                "1 minute ago",
                "1 minute ago",
                "2 minutes ago",
                "59 minutes ago",
                "1 hour ago",
                "1 hour ago",
                "2 hours ago",
                "23 hours ago",
                "1 day ago",
                "2 days ago",
            ]
        );
        // A start after now, from a clock that was set back.
        assert_eq!(super::ago(now + Duration::from_secs(5), now), "Just now");
    }

    /// Every value of the check against its row of the window's sentences, written out by hand.
    #[test]
    fn each_problem_of_the_check_has_its_sentence() {
        let nvidia = |installed, package, headers: Option<&str>| Problem::NoGraphicsDriver {
            maker: Maker::Nvidia,
            installed,
            package,
            headers: headers.map(str::to_owned),
        };
        let card = || "Radeon RX 7600".to_owned();
        let cases: Vec<(Problem, &str)> = vec![
            (
                Problem::NoGraphicsCard,
                "No ray-tracing graphics card found.",
            ),
            (
                Problem::NoVulkanLoader {
                    package: Some("vulkan-icd-loader"),
                },
                "Vulkan is missing on your system. Install vulkan-icd-loader and retry.",
            ),
            (
                Problem::NoVulkanLoader { package: None },
                "Vulkan is missing on your system. Install it and retry.",
            ),
            (
                nvidia(false, Some("nvidia-open-dkms"), None),
                "Your NVIDIA card has no usable driver. Install nvidia-open-dkms and retry.",
            ),
            (
                nvidia(false, Some("nvidia-open-dkms"), Some("linux-zen-headers")),
                "Your NVIDIA card has no usable driver. Install nvidia-open-dkms and \
                 linux-zen-headers, then retry.",
            ),
            (
                nvidia(false, None, None),
                "Your NVIDIA card has no usable driver. Install NVIDIA's driver and retry.",
            ),
            (
                Problem::NoGraphicsDriver {
                    maker: Maker::Other,
                    installed: false,
                    package: None,
                    headers: None,
                },
                "Your graphics card has no usable driver. Install its maker's driver and retry.",
            ),
            (
                nvidia(true, None, None),
                "Your NVIDIA card's driver is installed but not running. Restart your computer.",
            ),
            (
                Problem::GraphicsDriverCrashed {
                    status: "signal 11".to_owned(),
                },
                "Your graphics driver crashed. Restart your computer, and update the driver if it \
                 happens again.",
            ),
            (
                Problem::GraphicsDriverHung {
                    after: Duration::from_secs(10),
                },
                "Your graphics driver didn't respond for 10 seconds. Restart your computer.",
            ),
            (
                Problem::GraphicsDriverRefused {
                    reason: "VK_ERROR_INITIALIZATION_FAILED".to_owned(),
                },
                "Your graphics driver couldn't list your cards. Restart your computer, and \
                 reinstall the driver if it happens again.",
            ),
            (
                Problem::CardLacks {
                    card: card(),
                    features: vec![Feature::RayTracing],
                    old_driver: Some(OldDriver {
                        found: "Mesa 25.0.1".to_owned(),
                        needed: "Mesa 26.1",
                    }),
                },
                "Your Radeon RX 7600 needs driver Mesa 26.1 or newer (Mesa 25.0.1 installed).",
            ),
            (
                Problem::CardLacks {
                    card: "Radeon RX 580 Series".to_owned(),
                    features: vec![
                        Feature::Barycentrics,
                        Feature::MeshShaders,
                        Feature::RayTracing,
                    ],
                    old_driver: Some(OldDriver {
                        found: "Mesa 25.2.8".to_owned(),
                        needed: "Mesa 26.1",
                    }),
                },
                "Your Radeon RX 580 Series needs driver Mesa 26.1 or newer (Mesa 25.2.8 \
                 installed).",
            ),
            (
                Problem::CardLacks {
                    card: card(),
                    features: Vec::new(),
                    old_driver: Some(OldDriver {
                        found: "Mesa 25.0.1".to_owned(),
                        needed: "Mesa 26.1",
                    }),
                },
                FAULT,
            ),
            (
                Problem::CardLacks {
                    card: card(),
                    features: vec![Feature::MeshShaders, Feature::RayTracing],
                    old_driver: None,
                },
                "Your Radeon RX 7600 can't run the game: it lacks mesh shaders.",
            ),
            (
                Problem::TooLittleVideoMemory {
                    card: card(),
                    found: 3 * GIB,
                    needed: 4 * GIB,
                },
                "Your Radeon RX 7600 has 3.0\u{a0}GB of video memory, but the game needs \
                 4.0\u{a0}GB. No setting gets around this.",
            ),
            (
                Problem::TooLittleMemory {
                    found: 5 * GIB + GIB / 2 + 1,
                    needed: 8 * GIB,
                },
                "This computer has 5.5\u{a0}GB of RAM, but the game needs 8.0\u{a0}GB. No setting \
                 gets around this.",
            ),
            (
                Problem::NoWaylandSession,
                "The sandbox needs a Wayland session. Log in to one, or turn the sandbox off in \
                 Settings > Proton.",
            ),
            (
                Problem::FlatpakSandbox { steam: true },
                "To play, open SixStar outside Flatpak Steam’s sandbox.",
            ),
            (
                Problem::FlatpakSandbox { steam: false },
                "To play, open SixStar outside the Flatpak sandbox.",
            ),
            (
                Problem::MissingProgram {
                    program: "bwrap",
                    package: Some("bubblewrap"),
                },
                "The sandbox needs bubblewrap. Install bubblewrap and retry.",
            ),
            (
                Problem::MissingProgram {
                    program: "bwrap",
                    package: None,
                },
                "The sandbox needs bubblewrap. Install it and retry.",
            ),
            (
                Problem::MissingProgram {
                    program: "wireplumber",
                    package: Some("wireplumber"),
                },
                "Game sound needs wireplumber. Install wireplumber and retry.",
            ),
            (
                Problem::MissingProgram {
                    program: "pactl",
                    package: None,
                },
                "Game sound needs pactl. Install it and retry.",
            ),
            (
                Problem::MissingProgram {
                    program: "python3",
                    package: Some("python"),
                },
                "Python 3.10 or newer is required. Install python and retry.",
            ),
            (
                Problem::MissingProgram {
                    program: "python3",
                    package: None,
                },
                "Python 3.10 or newer is required. Install it and retry.",
            ),
            (
                Problem::MissingProgram {
                    program: "something-new",
                    package: None,
                },
                FAULT,
            ),
            (
                Problem::OldProgram {
                    program: "python3",
                    found: "3.9.2".to_owned(),
                    needed: "3.10",
                    package: Some("python3"),
                },
                "Python 3.10 or newer is required (3.9.2 installed). Update python3 and retry.",
            ),
            (
                Problem::OldProgram {
                    program: "pipewire",
                    found: "0.3.48".to_owned(),
                    needed: "0.3.52",
                    package: Some("pipewire"),
                },
                "The sandbox needs PipeWire 0.3.52 or newer (0.3.48 installed). Update PipeWire, \
                 or turn the sandbox off in Settings > Proton.",
            ),
            (
                Problem::PlainPulseAudio {
                    package: Some("pipewire-pulse"),
                },
                "The sandbox needs PipeWire 0.3.52 or newer, not PulseAudio. Replace PulseAudio \
                 with pipewire-pulse, or turn the sandbox off in Settings > Proton.",
            ),
            (
                Problem::NamespacesForbidden {
                    message: "bwrap: No permissions".to_owned(),
                    rule: NamespaceRule::Kernel,
                },
                "Your system blocks user namespaces for the sandbox. Allow them for bubblewrap.",
            ),
            (
                Problem::TooLittleSpace {
                    folder: "/mnt/games/sixstar".into(),
                    found: 12 * GIB,
                    needed: 15 * GIB,
                    missing: 3 * GIB,
                },
                "15.0\u{a0}GB free space is required. Free at least 3.0\u{a0}GB, or choose a \
                 different data folder in Settings.",
            ),
            (
                Problem::CardsUnknown {
                    reason: "no answer".to_owned(),
                },
                "Couldn't detect your graphics card, so no preset was picked for it.",
            ),
            (
                Problem::UnusedCard {
                    maker: Maker::Amd,
                    installed: false,
                    package: Some("vulkan-radeon"),
                    headers: None,
                },
                "The game will run on integrated graphics: your AMD card has no driver. Install \
                 vulkan-radeon to use it.",
            ),
            (
                Problem::UnusedCard {
                    maker: Maker::Amd,
                    installed: true,
                    package: None,
                    headers: None,
                },
                "The game will run on integrated graphics: your AMD card's driver isn't running. \
                 Restart your computer to use it.",
            ),
            (
                Problem::OldGraphicsDriver(OldDriver {
                    found: "590.12".to_owned(),
                    needed: "595",
                }),
                "The game needs graphics driver 595 or newer (590.12 installed).",
            ),
            (
                Problem::OldGraphicsDriver(OldDriver {
                    found: "Mesa 25.2.8".to_owned(),
                    needed: "Mesa 26.1",
                }),
                "The game needs graphics driver Mesa 26.1 or newer (Mesa 25.2.8 installed).",
            ),
            (
                Problem::NvidiaModesetOff,
                "The sandbox needs NVIDIA's kernel mode setting, which is off. \
                 Add nvidia-drm.modeset=1 to the kernel's command line and restart, or turn the \
                 sandbox off in Settings > Proton.",
            ),
            (
                Problem::NvidiaDeviceMissing {
                    node: PathBuf::from("/dev/nvidia-uvm"),
                },
                "The sandbox needs NVIDIA's device /dev/nvidia-uvm, which is \
                 missing. Restart the computer, or turn the sandbox off in \
                 Settings > Proton.",
            ),
            (
                Problem::NvidiaDeviceLocked {
                    node: PathBuf::from("/dev/nvidia0"),
                },
                "The sandbox can't open NVIDIA's device /dev/nvidia0, which only \
                 a group of users may open. Set the nvidia module's NVreg_DeviceFileMode to 0666 \
                 and restart, or turn the sandbox off in Settings > Proton.",
            ),
            (
                Problem::FaultyNvidiaDriver {
                    found: "595.58.03".to_owned(),
                    wanted: "620.73.04",
                },
                "Your NVIDIA driver is 595.58.03, on which the game crashes and \
                 hangs more often. Update to 620.73.04 or newer.",
            ),
            (
                Problem::FullNvidiaShaderCache {
                    folder: PathBuf::from("/data/game/cache/gl-shader-cache"),
                    size: 4 * GIB + GIB / 2,
                },
                "NVIDIA's shader cache in /data/game/cache/gl-shader-cache has \
                 grown to 4.5\u{a0}GB, and past 4 GB the game stutters again. Delete the folder; \
                 the next start builds it anew.",
            ),
            (
                Problem::HdrOnNvidia,
                "HDR is untested on NVIDIA cards. Turn it on only where your \
                 desktop shows HDR.",
            ),
            (
                Problem::PartialRayTracing { card: card() },
                "Your Radeon RX 7600 supports only part of the game's ray tracing, so indirect \
                 light looks dark.",
            ),
            (
                Problem::LowVideoMemory {
                    card: card(),
                    found: 6 * GIB,
                    recommended: 8 * GIB,
                },
                "Your Radeon RX 7600 has 6.0\u{a0}GB of video memory, less than the recommended \
                 8.0\u{a0}GB. A lighter preset was picked.",
            ),
            (
                Problem::LowMemory {
                    found: 15 * GIB + GIB / 2,
                    tight: 16 * GIB,
                },
                "This computer has 15.5\u{a0}GB of RAM. The game runs smoother with more than \
                 16.0\u{a0}GB. Close other programs before playing.",
            ),
            (
                Problem::LowSpaceForShaders {
                    left: 512 * (1 << 20),
                    needed: 20 * GIB,
                },
                "Only 512\u{a0}MB will be free after the download, and shaders need up to \
                 20.0\u{a0}GB. Free 19.5\u{a0}GB more.",
            ),
            (
                Problem::NoNtsync { old_kernel: true },
                "The game runs faster on Linux 6.14 or newer.",
            ),
            (
                Problem::NoNtsync { old_kernel: false },
                "The game runs faster with ntsync.",
            ),
            (
                Problem::NoDesktopPortal {
                    package: Some("xdg-desktop-portal-gtk"),
                },
                "The file chooser needs xdg-desktop-portal-gtk. Until it's installed, type the \
                 path.",
            ),
        ];
        for (value, sentence) in cases {
            assert_eq!(problem(&value), sentence, "{value:?}");
        }
    }

    /// The Windows rows name the values a person acts on.
    #[test]
    fn windows_advice_names_its_values() {
        let names = ["AVX2", "BMI2"];
        let lacks = problem(&Problem::ProcessorLacks {
            missing: vec![CpuFeature::Avx2, CpuFeature::Bmi2],
        });
        for name in names {
            assert!(lacks.contains(name), "{lacks}");
        }
        let old = problem(&Problem::DriverBefore2025 {
            maker: Maker::Nvidia,
            found: "560.94".to_owned(),
        });
        assert!(old.contains("NVIDIA") && old.contains("560.94"), "{old}");
        let commit = problem(&Problem::LowCommitRoom {
            free: 4 * GIB,
            needed: 8 * GIB,
        });
        assert!(
            commit.contains("4.0\u{a0}GB") && commit.contains("8.0\u{a0}GB"),
            "{commit}"
        );
    }

    /// No driver brings what an old card lacks: the sentence never promises that one works.
    #[test]
    fn an_old_card_on_an_old_driver_is_not_promised_a_driver_that_works() {
        let lacks = Problem::CardLacks {
            card: "Radeon RX 580 Series".to_owned(),
            features: vec![Feature::MeshShaders, Feature::RayTracing],
            old_driver: Some(OldDriver {
                found: "Mesa 25.2.8".to_owned(),
                needed: "Mesa 26.1",
            }),
        };
        assert!(lacks.blocks());
        let sentence = problem(&lacks);
        assert!(!sentence.contains("or newer works"), "{sentence}");
        assert!(sentence.contains("Radeon RX 580 Series"), "{sentence}");
        assert!(sentence.contains("Mesa 25.2.8"), "{sentence}");
        assert!(sentence.contains("Mesa 26.1"), "{sentence}");
    }

    #[test]
    fn an_amount_between_two_tenths_rounds_toward_what_is_safe_to_say() {
        let just_over = 4 * GIB + 1;
        assert_eq!(size(just_over, Round::Down), "4.0\u{a0}GB");
        assert_eq!(size(just_over, Round::Up), "4.1\u{a0}GB");
        assert_eq!(size(GIB - 1, Round::Up), "1.0\u{a0}GB");
        assert_eq!(size(GIB - 1, Round::Down), "1023\u{a0}MB");
        assert_eq!(size(4 * GIB, Round::Up), "4.0\u{a0}GB");
        assert_eq!(size(GIB, Round::Down), "1.0\u{a0}GB");
        assert_eq!(size(u64::MAX, Round::Up), "17179869184.0\u{a0}GB");
        assert_eq!(size(0, Round::Down), "0\u{a0}MB");
    }

    #[test]
    fn a_data_folder_without_links_says_so_and_a_missing_folder_names_it() {
        let home = Path::new("/home/someone");
        let error = StartError::DataFolder(crate::engine::state::DataFolderError::NoLinks {
            path: home.join("data"),
        });
        assert_eq!(
            start_error(&error, Some(home)),
            "The data folder ~/data is on a drive that can't make links, such as \
             a FAT or exFAT drive: downloads can't unpack there. Choose another data folder in \
             Settings."
        );
        assert_eq!(
            folder_error(&FolderError::WindowsVariable {
                folder: "data",
                variable: "LOCALAPPDATA"
            }),
            "SixStar can't find its data folder. Start it from your desktop's \
             menu."
        );
        assert_eq!(
            folder_error(&FolderError::HomeVariable {
                folder: "config",
                variable: "HOME"
            }),
            "SixStar can't find its settings folder. Start it from your \
             desktop's menu."
        );
    }

    /// U17, U18 and U22, and a download that broke off; one the person cancelled says nothing.
    #[test]
    fn every_end_of_the_new_launchers_download_has_its_sentence() {
        let home = Path::new("/home/someone");
        assert_eq!(
            launcher_saved("0.2.0", &home.join("Downloads"), Some(home)),
            "SixStar 0.2.0 saved to ~/Downloads. Close this window and start the shiny new file."
        );
        let version = || "0.2.0".to_owned();
        let address = || "https://one.example/sixstar".to_owned();
        let fetch = |source| LauncherError::Fetch {
            version: version(),
            source,
        };
        for (error, sentence) in [
            (
                LauncherError::Damaged {
                    version: version(),
                    source: FetchError::Cancelled,
                },
                Some("The SixStar 0.2.0 download was corrupted and deleted."),
            ),
            (
                LauncherError::Place {
                    version: version(),
                    path: home.join("Downloads/sixstar"),
                    source: std::io::ErrorKind::PermissionDenied.into(),
                },
                Some("Couldn't save to ~/Downloads."),
            ),
            (
                fetch(FetchError::NoConnection {
                    address: address(),
                    detail: "gone".to_owned(),
                }),
                Some("one.example is unreachable. Check your network."),
            ),
            (
                fetch(FetchError::DiskFull {
                    path: home.to_owned(),
                }),
                Some("The data folder's drive is full."),
            ),
            (fetch(FetchError::Cancelled), None),
        ] {
            assert_eq!(launcher_error(&error, Some(home)).as_deref(), sentence);
        }
    }

    /// What the preset's lines say where a fact is missing, or was measured on this very card.
    #[test]
    fn missing_facts_are_left_out() {
        assert_eq!(
            preset_advice(preset::Advice::LittleRam(512 << 20)),
            "With 1\u{a0}GB of RAM, busy scenes can stutter. Close other programs while playing."
        );
        let measured = preset::Frames {
            frames: 87.4,
            card: "One card".to_owned(),
            machine: "a bench".to_owned(),
            measured: true,
        };
        assert_eq!(
            frames(&measured),
            "87 FPS average, measured on this card (One card)."
        );
        assert_eq!(unknown_card(None), "Unknown card: lightest preset.");
    }

    #[test]
    fn settings_paths_show_the_home_folder_as_a_tilde() {
        let home = Path::new("/home/someone");
        let error = StartError::ConfigFolder {
            path: home.join(".config/sixstar"),
            source: std::io::Error::from(std::io::ErrorKind::PermissionDenied),
        };
        assert_eq!(
            start_error(&error, Some(home)),
            "Can't open the settings folder ~/.config/sixstar."
        );
        let recovered = Recovered {
            reason: Unreadable::Version(7),
            kept_as: home.join(".config/sixstar/settings.json.unreadable"),
        };
        assert_eq!(
            super::recovered(&recovered, Some(home)),
            "Your settings are from a newer SixStar. Using the recommended ones. Newer file kept \
             as ~/.config/sixstar/settings.json.unreadable."
        );
    }

    /// graphics.md: a start refused by larp's settings files gets a sentence of its own, never
    /// the internal-fault sentence, and another file's refusal stays the fault's.
    #[cfg(any(target_os = "linux", windows))]
    #[test]
    fn a_start_refused_by_the_settings_files_has_its_own_sentence() {
        let path = Path::new("/data/game/data/00000000/settings.ini");
        let refused = |path: &Path, reason: &str| {
            super::graphics_file_refusal(path, &std::io::Error::other(reason))
        };
        assert_eq!(
            refused(path, "it changed after the start was planned").as_deref(),
            Some(super::GRAPHICS_CHANGED)
        );
        assert_eq!(
            refused(
                path,
                "it cannot be written: No space left on device (os error 28)"
            )
            .as_deref(),
            Some(super::GRAPHICS_FULL)
        );
        assert_eq!(
            refused(
                path,
                "it cannot be replaced: There is not enough space on the disk."
            )
            .as_deref(),
            Some(super::GRAPHICS_FULL)
        );
        assert_eq!(
            refused(path, "a link is in the way").as_deref(),
            Some(super::GRAPHICS_IN_THE_WAY)
        );
        assert_eq!(
            refused(path, "the temporary file is a link").as_deref(),
            Some(super::GRAPHICS_IN_THE_WAY)
        );
        assert_eq!(
            refused(path, "a folder is in its place").as_deref(),
            Some(super::GRAPHICS_IN_THE_WAY)
        );
        assert_eq!(
            refused(path, "it is larger than 1 MiB").as_deref(),
            Some(super::GRAPHICS_TOO_LARGE)
        );
        assert_eq!(
            refused(path, "it cannot be read: Permission denied (os error 13)").as_deref(),
            Some(super::GRAPHICS_UNREADABLE)
        );
        assert_eq!(
            refused(
                Path::new("/data/game/data/00000000/menu_style.ini.new"),
                "it is not there"
            )
            .as_deref(),
            Some(super::GRAPHICS_UNWRITABLE)
        );
        assert_eq!(
            refused(
                Path::new("/data/game/data/batch.cmd"),
                "No such file or directory (os error 2)"
            ),
            None
        );
        assert_eq!(
            refused(
                Path::new("/data/save-store/00000000/graphics.json.new"),
                "the temporary file is a folder"
            )
            .as_deref(),
            Some(super::GRAPHICS_IN_THE_WAY)
        );
    }

    #[test]
    fn storage_sizes_read_as_bytes_megabytes_and_gigabytes() {
        assert_eq!(storage_size(0), "0\u{a0}B");
        assert_eq!(storage_size(1023), "1023\u{a0}B");
        assert_eq!(storage_size(1024), "1\u{a0}KB");
        assert_eq!(storage_size(620 * (1 << 20)), "620\u{a0}MB");
        assert_eq!(storage_size(9_027_400_501), "8.4\u{a0}GB");
        assert_eq!(storage_total([9_027_400_501]), "8.4\u{a0}GB");
        assert_eq!(storage_freed(0), "Nothing was freed.");
        assert_eq!(storage_freed(5), "Freed 5\u{a0}B.");
    }

    /// F1: the total adds up the sizes the rows show, so the displayed rows and the displayed
    /// total agree however each one is rounded down.
    #[test]
    fn storage_totals_are_the_sum_of_the_sizes_their_rows_show() {
        // Rows show 3, 4, 3, 2, 7 and 8 KB: 27 KB, though the exact sum is 29670 bytes.
        assert_eq!(
            storage_total([3474, 4174, 3852, 2248, 7239, 8683]),
            "27\u{a0}KB"
        );
        // Rows show 1 KB, 362 B, 195 B, 1 KB, 0 B and 1001 B: 3606 B, shown as 3 KB.
        assert_eq!(storage_total([1500, 362, 195, 1700, 0, 1001]), "3\u{a0}KB");
        // Rows show 2.4, 1.8 and 3.1 GB, then 620, 480 and 34 MB: 8.4 GB together.
        assert_eq!(
            storage_total([
                24 * (1 << 30) / 10 + 1,
                18 * (1 << 30) / 10 + 1,
                31 * (1 << 30) / 10 + 1,
                620 * (1 << 20),
                480 * (1 << 20),
                34 * (1 << 20),
            ]),
            "8.4\u{a0}GB"
        );
    }

    #[test]
    fn the_clear_questions_name_what_goes_and_stays_and_its_size() {
        for (part, bytes, frees, goes, stays) in [
            (
                StorageClear::ShaderCache,
                620 * (1 << 20),
                Some("Frees 620\u{a0}MB."),
                "shaders",
                "saves",
            ),
            (
                StorageClear::DownloadedUpdates,
                480 * (1 << 20),
                Some("Frees 480\u{a0}MB."),
                "downloads",
                "next start uses",
            ),
            (
                StorageClear::Logs,
                34 * (1 << 20),
                None,
                "logs of your games",
                "play time",
            ),
        ] {
            let (title, text, name) = storage_ask(part, bytes);
            assert!(title.ends_with('?'), "{title}");
            assert!(name.starts_with("Clear "), "{name}");
            match frees {
                Some(frees) => assert!(text.contains(frees), "{text}"),
                None => assert!(!text.contains("Frees"), "{text}"),
            }
            assert!(text.contains(goes), "{text}");
            assert!(text.contains(stays), "{text}");
        }
    }

    #[test]
    fn what_a_clear_left_names_its_path_with_a_person_s_reason() {
        use crate::engine::storage::Reason;
        let path = Path::new("game/cache/larp");
        let link = storage_stayed(path, Reason::Link);
        assert!(link.contains("game/cache/larp"), "{link}");
        assert!(link.contains("link"), "{link}");
        assert_ne!(
            link.trim_end_matches('.'),
            "Couldn't remove game/cache/larp"
        );
        for (reason, words) in [
            (Reason::NotAFolder, "file"),
            (Reason::NotAFile, "folder"),
            (Reason::UnreadableRecord, "version"),
            (Reason::PermissionDenied, "permission"),
            (Reason::InUse, "program"),
        ] {
            let line = storage_stayed(path, reason);
            assert!(line.contains(words), "{line}");
        }
        let busy = storage_clear_problem(&storage::Error::Busy);
        assert!(busy.contains("data folder"), "{busy}");
        let no_list = storage_clear_problem(&storage::Error::NoList);
        assert!(no_list.contains("the downloads"), "{no_list}");
        let file = storage_clear_problem(&storage::Error::File {
            path: PathBuf::from("/data/logs"),
            source: std::io::Error::from(std::io::ErrorKind::PermissionDenied),
        });
        assert!(
            file.contains("/data/logs") && file.contains("permission"),
            "{file}"
        );
        let count = storage_measure_problem(&storage::Error::File {
            path: PathBuf::from("/data/game/cache/bad"),
            source: std::io::Error::from(std::io::ErrorKind::PermissionDenied),
        });
        assert!(count.contains("/data/game/cache/bad"), "{count}");
        assert!(!count.contains("remove"), "{count}");
    }

    #[test]
    fn add_to_steam_says_each_account_s_outcome_and_the_flatpak_command() {
        use crate::engine::steam::{Failure, FlatpakGrant, Outcome, Report, User};
        let user = |id: &str, flatpak: bool, outcome: Outcome| User {
            root: Path::new("/home/someone/.local/share/Steam").into(),
            flatpak,
            id: id.to_owned(),
            file: PathBuf::from(format!("/steam/userdata/{id}/config/shortcuts.vdf")),
            outcome,
        };
        let report = |found, flatpak_grant, users| Report {
            found,
            flatpak_grant,
            users,
            folder_failures: Vec::new(),
        };

        let none = steam_report(&report(false, FlatpakGrant::NotInstalled, Vec::new()));
        assert_eq!(none.0.len(), 1);
        assert!(!none.0[0].error);
        assert!(!none.2 && none.1.is_empty());

        let no_users = steam_report(&report(true, FlatpakGrant::NotInstalled, Vec::new()));
        assert_eq!(no_users.0.len(), 1);
        assert!(!no_users.0[0].error);
        assert!(!no_users.2 && no_users.1.is_empty());

        let added = steam_report(&report(
            true,
            FlatpakGrant::NotInstalled,
            vec![user("100", false, Outcome::Added)],
        ));
        assert_eq!(added.0.len(), 1);
        assert!(added.2 && !added.0[0].error);
        assert_eq!(added.1, "");

        let there = steam_report(&report(
            true,
            FlatpakGrant::NotInstalled,
            vec![user("100", false, Outcome::AlreadyThere)],
        ));
        assert!(there.2);
        assert!(there.0.is_empty(), "the row's check says it");

        // Two accounts, each with its own outcome; the added one is not hidden by the failed one.
        let mixed = steam_report(&report(
            true,
            FlatpakGrant::NotInstalled,
            vec![
                user("100", false, Outcome::Added),
                user(
                    "200",
                    false,
                    Outcome::Failed(Failure::NotShortcuts(PathBuf::from(
                        "/steam/userdata/200/config/shortcuts.vdf",
                    ))),
                ),
            ],
        ));
        assert!(!mixed.2, "the button is spent though an account failed");
        assert_eq!(mixed.0.len(), 3);
        assert!(!mixed.0[0].error && mixed.0[0].text.contains("100"));
        assert!(
            mixed.0[1].error
                && mixed.0[1].text.contains("200")
                && mixed.0[1]
                    .text
                    .contains("/steam/userdata/200/config/shortcuts.vdf")
        );
        assert!(!mixed.0[2].error && mixed.0[2].text.contains("Steam shows it"));

        // Running Steam keeps the button ready, and differs from an unknown state.
        let running = steam_report(&report(
            true,
            FlatpakGrant::NotInstalled,
            vec![user("100", false, Outcome::Failed(Failure::SteamRunning))],
        ));
        let unknown = steam_report(&report(
            true,
            FlatpakGrant::NotInstalled,
            vec![user(
                "100",
                false,
                Outcome::Failed(Failure::SteamUnknown {
                    reason: "no process list".into(),
                }),
            )],
        ));
        assert!(!running.2 && running.0[0].error);
        assert!(!unknown.2 && unknown.0[0].error);
        assert_ne!(running.0[0].text, unknown.0[0].text);

        // Every file failure names the file.
        for (failure, path) in [
            (
                Failure::NotShortcuts(PathBuf::from("/a/shortcuts.vdf")),
                "/a/shortcuts.vdf",
            ),
            (
                Failure::Read {
                    path: PathBuf::from("/b/shortcuts.vdf"),
                    reason: "denied".into(),
                },
                "/b/shortcuts.vdf",
            ),
            (
                Failure::Write {
                    path: PathBuf::from("/c/shortcuts.vdf"),
                    reason: "full".into(),
                },
                "/c/shortcuts.vdf",
            ),
            (
                Failure::Changed(PathBuf::from("/h/shortcuts.vdf")),
                "/h/shortcuts.vdf",
            ),
            (
                Failure::Unsafe(PathBuf::from("/d/shortcuts.vdf")),
                "/d/shortcuts.vdf",
            ),
            (
                Failure::NotUtf8(PathBuf::from("/e/shortcuts.vdf")),
                "/e/shortcuts.vdf",
            ),
            (
                Failure::ReadBack(PathBuf::from("/f/shortcuts.vdf")),
                "/f/shortcuts.vdf",
            ),
            (
                Failure::TooLarge(PathBuf::from("/g/shortcuts.vdf")),
                "/g/shortcuts.vdf",
            ),
        ] {
            let one = steam_report(&report(
                true,
                FlatpakGrant::NotInstalled,
                vec![user("100", false, Outcome::Failed(failure))],
            ));
            assert!(one.0[0].error, "{path}");
            assert!(one.0[0].text.contains(path), "{}", one.0[0].text);
            assert!(!one.2);
        }

        // Flatpak Steam without its permission: the sentence and the one command, two hyphens
        // each time.
        let flatpak = steam_report(&report(
            true,
            FlatpakGrant::Missing,
            vec![user("100", true, Outcome::Added)],
        ));
        assert!(flatpak.2);
        assert_eq!(flatpak.0.len(), 2);
        assert!(flatpak.0[1].error);
        assert_eq!(flatpak.1, STEAM_FLATPAK_COMMAND);
        assert_eq!(flatpak.1.matches("--").count(), 2);
        let granted = steam_report(&report(
            true,
            FlatpakGrant::Granted,
            vec![user("100", true, Outcome::Added)],
        ));
        assert_eq!(granted.0.len(), 1);
        assert_eq!(granted.1, "");

        // The command shows only when a Flatpak account really got the entry.
        let missed = steam_report(&report(
            true,
            FlatpakGrant::Missing,
            vec![user(
                "100",
                true,
                Outcome::Failed(Failure::NotShortcuts(PathBuf::from("/s/shortcuts.vdf"))),
            )],
        ));
        assert_eq!(missed.1, "");
        let native_only = steam_report(&report(
            true,
            FlatpakGrant::Missing,
            vec![user("100", false, Outcome::Added)],
        ));
        assert_eq!(native_only.1, "");

        // A Steam folder whose accounts could not be read is named, not called empty.
        let unreadable = steam_report(&Report {
            found: true,
            flatpak_grant: FlatpakGrant::NotInstalled,
            users: Vec::new(),
            folder_failures: vec![crate::engine::steam::FolderFailure {
                root: PathBuf::from("/home/someone/.local/share/Steam"),
                flatpak: false,
                failure: Failure::Unsafe(PathBuf::from(
                    "/home/someone/.local/share/Steam/userdata",
                )),
            }],
        });
        assert_eq!(unreadable.0.len(), 1);
        assert!(unreadable.0[0].error);
        assert!(
            unreadable.0[0].text.contains("Steam folder")
                && unreadable.0[0]
                    .text
                    .contains("/home/someone/.local/share/Steam/userdata")
                && unreadable.0[0].text.contains("link")
        );
        assert!(!unreadable.2 && unreadable.1.is_empty());
    }

    /// A link's host the engine refuses as private says so, never that the network is down or
    /// that the link is no repository link.
    #[test]
    fn a_host_refused_as_private_says_so() {
        let address = "https://internal.example/api/v1/repos/maker/larp/releases?limit=30";
        let sentence = own_lookup_error(
            &LookupError::PrivateNetwork {
                address: address.to_owned(),
            },
            "internal.example/maker/larp",
        );
        assert!(sentence.contains("private network"), "{sentence}");
        assert!(!sentence.contains("unreachable"), "{sentence}");
        assert!(!sentence.contains("isn't a repository link"), "{sentence}");
    }

    /// F6: a build's download that the engine refused for naming this computer or a private
    /// network says so, never that the network is down; another failed connection still says
    /// the host is unreachable.
    #[cfg(any(target_os = "linux", windows))]
    #[test]
    fn a_private_network_download_address_says_so() {
        let build = "larp (forge.example/maker/larp)";
        let refused = InstallError::Fetch {
            id: "larp".to_owned(),
            version: "v1.3.1".to_owned(),
            source: Box::new(FetchError::NoConnection {
                address: "https://internal.example/larp.zip".to_owned(),
                detail: format!(
                    "error sending request: dns error: the host names {}",
                    crate::engine::fetch::PRIVATE_NETWORK
                ),
            }),
        };
        let sentence = install_error(&refused, build);
        assert!(sentence.contains("private network"), "{sentence}");
        assert!(!sentence.contains("unreachable"), "{sentence}");
        let offline = InstallError::Fetch {
            id: "larp".to_owned(),
            version: "v1.3.1".to_owned(),
            source: Box::new(FetchError::NoConnection {
                address: "https://internal.example/larp.zip".to_owned(),
                detail: "connection refused".to_owned(),
            }),
        };
        assert_eq!(
            install_error(&offline, build),
            "internal.example is unreachable. Check your network."
        );
        let redirected = InstallError::Fetch {
            id: "larp".to_owned(),
            version: "v1.3.1".to_owned(),
            source: Box::new(FetchError::NotHttps {
                address: "http://127.0.0.1:9/larp.zip".to_owned(),
            }),
        };
        assert_eq!(
            install_error(&redirected, build),
            "The download address of larp (forge.example/maker/larp) is not a public HTTPS address."
        );
    }

    /// A maker's host that refuses this computer (403, 410, 451) says so and offers another
    /// build or link; 404 says the repository is not there; any other failed status keeps its
    /// retry sentence.
    #[cfg(any(target_os = "linux", windows))]
    #[test]
    fn a_host_that_refuses_this_computer_says_so() {
        let refused = "https://maker.example/api/repos/maker/fast/releases?limit=30";
        for status in [403, 410, 451] {
            let sentence = lookup_error(
                &LookupError::Status {
                    address: refused.to_owned(),
                    status,
                },
                "Fast",
            );
            assert!(
                sentence.contains("maker.example refuses this computer"),
                "{status}: {sentence}"
            );
            assert!(
                !sentence.contains("Try again later"),
                "{status}: {sentence}"
            );
        }
        let missing = lookup_error(
            &LookupError::Status {
                address: refused.to_owned(),
                status: 404,
            },
            "Fast",
        );
        assert_eq!(missing, "maker.example has no such repository.");
        let other = lookup_error(
            &LookupError::Status {
                address: refused.to_owned(),
                status: 500,
            },
            "Fast",
        );
        assert_eq!(
            other,
            "maker.example didn't answer properly. Try again later."
        );

        for status in [403, 410, 451] {
            let refused = InstallError::Fetch {
                id: "fast".to_owned(),
                version: "v1".to_owned(),
                source: Box::new(FetchError::Status {
                    address: "https://maker.example/fast/v1.zip".to_owned(),
                    status,
                }),
            };
            let sentence = install_error(&refused, "Fast");
            assert!(
                sentence.contains("maker.example refuses this computer"),
                "{status}: {sentence}"
            );
            assert!(
                !sentence.contains("Try again later"),
                "{status}: {sentence}"
            );
        }
        let missing = InstallError::Fetch {
            id: "fast".to_owned(),
            version: "v1".to_owned(),
            source: Box::new(FetchError::Status {
                address: "https://maker.example/fast/v1.zip".to_owned(),
                status: 404,
            }),
        };
        assert_eq!(
            install_error(&missing, "Fast"),
            "maker.example won't send Fast right now. Try again later."
        );

        let larp = "https://forge.example/api/v1/repos/maker/larp/releases";
        for status in [403, 410, 451] {
            let sentence = own_lookup_error(
                &LookupError::Status {
                    address: larp.to_owned(),
                    status,
                },
                "forge.example/maker/larp",
            );
            assert!(
                sentence.contains("forge.example refuses this computer"),
                "{status}: {sentence}"
            );
            assert!(
                !sentence.contains("Try again later"),
                "{status}: {sentence}"
            );
        }
        let missing = own_lookup_error(
            &LookupError::Status {
                address: larp.to_owned(),
                status: 404,
            },
            "forge.example/maker/larp",
        );
        assert_eq!(missing, "forge.example has no such repository.");
        let other = own_lookup_error(
            &LookupError::Status {
                address: larp.to_owned(),
                status: 500,
            },
            "forge.example/maker/larp",
        );
        assert_eq!(
            other,
            "forge.example didn't answer properly. Try again later."
        );
        let refused = lookup_error(
            &LookupError::Unreadable {
                address: larp.to_owned(),
                detail: "the release names a file at an address the launcher does not take"
                    .to_owned(),
                refused: true,
            },
            "forge.example/maker/larp",
        );
        assert_eq!(
            refused,
            "forge.example's release list was refused. Try again later or pick another build."
        );
    }

    /// K1: a settings file whose only known names were left out says nothing was imported, with
    /// the skipped count and the reason, not that nothing happened at all.
    #[test]
    fn an_import_of_only_left_out_names_does_not_say_nothing_happened() {
        let skipped_one = import_done(0, 1, true, 0);
        let imported_one = import_done(5, 1, true, 0);
        let suffix = imported_one
            .strip_prefix("Imported 5 settings.")
            .expect("the count first");
        assert!(
            !skipped_one.starts_with("Imported"),
            "a zero import is not a positive count: {skipped_one:?}"
        );
        assert!(
            skipped_one.ends_with(suffix),
            "the skipped count and reason follow the prefix: {skipped_one:?}"
        );
        assert_ne!(skipped_one, import_done(0, 1, false, 0));
    }

    #[test]
    fn the_first_start_and_a_build_progress_name_their_size() {
        assert_eq!(first_start(0), "First start: 10 to 30 minutes.");
        assert_eq!(
            first_start(900 << 20),
            "First start: 900\u{a0}MB, then 10 to 30 minutes."
        );
        assert_eq!(
            build_work_of(
                BuildWork::Installing(Progress::Active {
                    done: 41,
                    total: 100,
                }),
                Some(96 << 20),
            ),
            "Downloading: 41% of 96\u{a0}MB"
        );
        assert_eq!(
            build_work_of(BuildWork::Starting, Some(96 << 20)),
            "Downloading: 96\u{a0}MB"
        );
        assert_eq!(
            build_work_of(BuildWork::Starting, None),
            "Starting the download…"
        );
    }

    /// The reasons of builds that do not fit, the chosen card's sentences and the line beside Play
    /// name the systems and makers in the entry's order, the system first and alone where the
    /// chosen card and Play speak.
    #[test]
    fn a_build_that_does_not_fit_names_the_systems_then_the_cards() {
        use crate::engine::builds::Fit;
        use crate::engine::list::{CardMaker, System};
        use crate::engine::setup::OtherCards;
        let systems = |list: &[System], cards| Fit::OtherSystems {
            systems: list.to_vec(),
            cards,
        };
        assert_eq!(
            build_reason(&systems(&[System::Linux], None)),
            "Made for Linux."
        );
        assert_eq!(
            build_reason(&systems(&[System::Linux, System::MacOs], None)),
            "Made for Linux and macOS."
        );
        assert_eq!(
            build_reason(&systems(
                &[System::Windows, System::Linux, System::MacOs],
                None
            )),
            "Made for Windows, Linux and macOS."
        );
        assert_eq!(
            build_reason(&systems(
                &[System::Windows],
                Some(OtherCards::Of(vec![CardMaker::Amd]))
            )),
            "Made for Windows. Made for AMD cards."
        );
        assert_eq!(
            build_reason(&systems(
                &[System::Windows],
                Some(OtherCards::NotOf(CardMaker::Nvidia))
            )),
            "Made for Windows. Not made for NVIDIA cards."
        );
        assert_eq!(
            build_reason(&Fit::OtherCards(OtherCards::Of(vec![CardMaker::Amd]))),
            "Made for AMD cards."
        );
        assert_eq!(
            build_reason(&Fit::OtherCards(OtherCards::Of(vec![
                CardMaker::Amd,
                CardMaker::Nvidia,
                CardMaker::Intel,
            ]))),
            "Made for AMD, NVIDIA and Intel cards."
        );
        assert_eq!(
            build_reason(&Fit::OtherCards(OtherCards::NotOf(CardMaker::Nvidia))),
            "Not made for NVIDIA cards."
        );
        assert_eq!(build_reason(&Fit::Fits), "");
        assert_eq!(
            build_chosen_reason(&systems(&[System::Linux], None)),
            "This build is made for Linux. Pick another one."
        );
        assert_eq!(
            build_chosen_reason(&systems(&[System::Linux, System::MacOs], None)),
            "This build is made for Linux and macOS. Pick another one."
        );
        assert_eq!(
            build_chosen_reason(&systems(
                &[System::Windows],
                Some(OtherCards::Of(vec![CardMaker::Amd]))
            )),
            "This build is made for Windows. Pick another one."
        );
        assert_eq!(
            build_chosen_reason(&Fit::OtherCards(OtherCards::Of(vec![CardMaker::Amd]))),
            "This build needs an AMD card. Pick another one."
        );
        assert_eq!(
            build_chosen_reason(&Fit::OtherCards(OtherCards::NotOf(CardMaker::Nvidia))),
            "This build isn't for NVIDIA cards. Pick another one."
        );
        assert_eq!(
            files_error(
                &setup::FilesError::BuildNotForSystem {
                    name: "Fast".to_owned(),
                    systems: vec![System::Linux, System::MacOs],
                },
                None,
            ),
            "Fast is made for Linux and macOS. Pick another build."
        );
        assert_eq!(
            files_error(
                &setup::FilesError::BuildNotForCard {
                    name: "Fast".to_owned(),
                    cards: OtherCards::Of(vec![CardMaker::Amd]),
                },
                None,
            ),
            "Fast needs an AMD card. Pick another build."
        );
        assert_eq!(
            setup::FilesError::BuildNotForSystem {
                name: "Fast".to_owned(),
                systems: vec![System::Linux],
            }
            .to_string(),
            "the build Fast chosen to start is made for another system"
        );
    }
}

/// MW-13, MW-15 and the typed-path box, as Windows words them.
#[cfg(all(test, windows))]
mod windows_tests {
    use std::path::PathBuf;

    use super::*;
    use crate::engine::mods::Error;

    #[test]
    fn a_missing_mod_file_and_a_missing_helper_carry_the_antivirus_line_on_windows() {
        let missing = Error::Missing {
            name: "Lamp".to_owned(),
            file: "lamp.asi".to_owned(),
        };
        assert_eq!(
            mod_error(&missing),
            "Lamp is missing its file lamp.asi. Turn it off, or remove it and add it again. Your \
             antivirus may have removed it."
        );
        assert!(
            missing
                .to_string()
                .ends_with("Your antivirus may have removed it.")
        );
        let helper = Error::Helper {
            name: "Shared hook".to_owned(),
        };
        assert_eq!(
            mod_error(&helper),
            "Shared hook was changed or removed. Remove a mod that needs it, then install that \
             mod again. Your antivirus may have removed it."
        );
        assert!(
            helper
                .to_string()
                .ends_with("Your antivirus may have removed it.")
        );
    }

    #[test]
    fn the_store_is_named_tools_mods_windows_with_single_backslashes() {
        for error in [Error::Store, Error::Newer] {
            let sentence = mod_error(&error);
            assert!(sentence.contains(r"tools\.mods-windows"), "{sentence}");
            assert!(!sentence.contains("tools/.mods"), "{sentence}");
            assert!(!sentence.contains(r"\\"), "{sentence}");
            assert!(error.to_string().contains(r"tools\.mods-windows"));
        }
    }

    #[test]
    fn a_file_in_use_is_named_by_its_path() {
        let inside = PathBuf::from(r"D:\data\tools\.mods-windows\pkg-one\installed.json");
        assert_eq!(
            mod_error(&Error::InUse(inside)),
            r#"Another program is using "tools\.mods-windows\pkg-one\installed.json". Close it and try again."#
        );
        let outside = PathBuf::from(r"D:\game\mods\own.asi");
        assert_eq!(
            mod_error(&Error::InUse(outside)),
            r#"Another program is using "D:\game\mods\own.asi". Close it and try again."#
        );
    }

    #[test]
    fn a_held_file_of_a_start_or_the_store_is_named_by_its_path_in_the_window_and_on_the_terminal()
    {
        let inside = PathBuf::from(r"D:\data\tools\.mods-windows\game-mods.json");
        let said = r#"Another program is using "tools\.mods-windows\game-mods.json". Close it and try again."#;
        let held = Error::InUse(inside.clone());
        assert_eq!(held.to_string(), said);
        assert_eq!(mod_error(&held), said);
        let setup_held = SetupError::InUse {
            path: inside.clone(),
        };
        assert_eq!(setup_error(&setup_held), said);
        assert_eq!(setup_held.to_string(), said);
        let fetched = SetupError::Fetch {
            part: setup::Part::Larp,
            version: "v1".to_owned(),
            source: FetchError::InUse { path: inside },
        };
        assert_eq!(setup_error(&fetched), said);
        assert_eq!(fetched.to_string(), said);
        let outside = PathBuf::from(r"D:\data\tools\.setup\larp\v1\bin\mods\m.asi");
        let shown = r#"Another program is using "tools\.setup\larp\v1\bin\mods\m.asi". Close it and try again."#;
        let setup_outside = SetupError::InUse { path: outside };
        assert_eq!(setup_error(&setup_outside), shown);
        assert_eq!(setup_outside.to_string(), shown);
    }

    #[test]
    fn a_place_of_the_mods_is_shown_with_single_backslashes() {
        for (path, shown) in [
            (
                r"D:\data\tools\.mods-windows\pkg-one\beam.asi",
                r#""tools\.mods-windows\pkg-one\beam.asi""#,
            ),
            (
                r"D:\data\tools\.setup\larp\v1\bin\mods",
                r#""tools\.setup\larp\v1\bin\mods""#,
            ),
            (r"D:\hop\x", r#""D:\hop\x""#),
        ] {
            assert_eq!(mod_place(Path::new(path)), shown);
        }
    }

    #[test]
    fn a_typed_mod_path_asks_for_a_drive_path() {
        assert_eq!(
            MOD_FULL_PATH,
            r"The mod path needs a full path, starting with a drive such as C:\."
        );
    }
}
