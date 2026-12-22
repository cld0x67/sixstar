//! The window's sentences for what the engine reports. An engine error's own text never reaches the
//! window: it goes to the terminal, and each value here has one sentence of its own.
//!
//! The sentences the Linux window shows are carried over to Windows and macOS by row P10, which
//! uses this same set.

#![cfg_attr(
    not(target_os = "linux"),
    expect(
        dead_code,
        reason = "the sentences the Linux window shows; their Windows and macOS forms are row P10's"
    )
)]

use std::path::Path;
use std::time::SystemTime;

#[cfg(target_os = "linux")]
use crate::engine::builds::{InstallError, LookupError};
#[cfg(target_os = "linux")]
use crate::engine::fetch::FetchError;
#[cfg(target_os = "linux")]
use crate::engine::find::join::JoinError;
use crate::engine::find::{Character, Stop};
#[cfg(target_os = "linux")]
use crate::engine::hardware::{
    self, Feature, Maker, NamespaceRule, PYTHON, Problem, SOUND_PROGRAMS,
};
#[cfg(target_os = "linux")]
use crate::engine::setup::{self, SetupError};
#[cfg(target_os = "linux")]
use crate::engine::state::LogError;
use crate::engine::state::{FolderError, Recovered, StartError, Unreadable};
#[cfg(target_os = "linux")]
use crate::engine::{audio, launch, sandbox};
use crate::ui::screen::{BuildWork, Ending, Progress, Source, Which};
#[cfg(target_os = "linux")]
use crate::ui::view::printable;

/// For whatever has no sentence of its own: the launcher's own fault.
pub(crate) const FAULT: &str = "Sixstar ran into a fault of its own, so the game wasn't started. \
                                Open Logs, and send the report from there.";
pub(crate) const NOT_SAVED: &str = "Sixstar couldn't save this change, so it lasts only until you \
                                    close Sixstar. Check that the drive isn't full.";
/// Beside the data folder when the folder the person chose could not be written to the settings,
/// which leave the data folder as it was.
#[cfg(target_os = "linux")]
pub(crate) const DATA_FOLDER_NOT_SAVED: &str =
    "Sixstar couldn't save the data folder you chose. Check that the drive isn't full.";

pub(crate) const NO_GAME_FOLDER: &str = "Neither this folder nor the folders in it hold the \
                                         game's files. Choose the folder that does.";
pub(crate) const UNREADABLE_CONFIG: &str = "This folder holds the game's files, but the file \
                                            naming its exe can't be read. Copy the game folder \
                                            again, or choose the exe yourself.";
pub(crate) const SEVERAL_FOLDERS: &str =
    "Several folders in here hold the game's files. Pick one from the list.";
pub(crate) const SEVERAL_EXES: &str =
    "Several files here could be the game's exe. Pick one from the list.";
pub(crate) const SEVERAL_NAMING: &str =
    "Several game folders name this exe. Pick one from the list.";
pub(crate) const STOPPED_WITH_MATCH: &str = "This drive holds too many files to search them all, \
                                             so there may be more matches. Check the one found, \
                                             or choose it yourself.";
pub(crate) const UNREADABLE_NEARBY: &str = "Some folders nearby couldn't be read, so it may lie \
                                            in one of them. Choose it yourself.";

/// No match, because the search stopped early; `other` is the slot that stayed empty.
pub(crate) fn stopped_without_match(other: Which) -> String {
    let other = match other {
        Which::Folder => "folder",
        Which::Exe => "exe",
    };
    format!(
        "Sixstar stopped searching because this drive holds too many files. Choose the {other} \
         yourself."
    )
}

const GIB: u64 = 1 << 30;
const MIB: u64 = 1 << 20;
const NO_BREAK_SPACE: char = '\u{a0}';
const TURN_SANDBOX_OFF: &str = "or turn the sandbox off in More settings, Advanced.";

/// Which way an amount that falls between two shown values goes.
#[derive(Clone, Copy)]
enum Round {
    /// What there is: never more than is there.
    Down,
    /// What is needed: never less than it takes.
    Up,
}

/// One sentence for each thing the system check finds.
#[cfg(target_os = "linux")]
pub(crate) fn problem(problem: &Problem) -> String {
    use Round::{Down, Up};
    match problem {
        Problem::NoGraphicsCard => "Sixstar can't find a graphics card. The game needs one that \
                                   can do ray tracing."
            .to_owned(),
        Problem::NoVulkanLoader { package } => {
            let fix = match package {
                Some(package) => format!("Install the {package} package."),
                None => "Install Vulkan support for your system.".to_owned(),
            };
            format!("Your system is missing Vulkan, which the game draws with. {fix}")
        }
        Problem::NoGraphicsDriver {
            maker: Maker::Other,
            installed: false,
            ..
        } => "Your graphics card has no driver the game can use. Install its maker's driver."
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
                    format!("Install the {package} and {headers} packages.")
                }
                (Some(package), None) => format!("Install the {package} package."),
                (None, _) => format!("Install {maker}'s driver for your system."),
            };
            format!("Your {maker} card has no driver the game can use. {fix}")
        }
        Problem::NoGraphicsDriver {
            maker,
            installed: true,
            ..
        } => format!(
            "Your {}'s driver is installed but not running yet. Restart the computer.",
            card_of(*maker)
        ),
        Problem::GraphicsDriverCrashed { .. } => "Your graphics driver crashed when Sixstar asked \
                                                  about your card. Restart the computer, and \
                                                  update the driver if it happens again."
            .to_owned(),
        Problem::GraphicsDriverHung { after } => format!(
            "Your graphics driver didn't answer for {} seconds. Restart the computer, then open \
             Sixstar again.",
            after.as_secs()
        ),
        Problem::GraphicsDriverRefused { .. } => "Your graphics driver wouldn't name your cards. \
                                                  Restart the computer, and reinstall the driver \
                                                  if it happens again."
            .to_owned(),
        Problem::CardLacks {
            card,
            features,
            old_driver: Some(old),
        } => match feature_names(features) {
            Some(features) => format!(
                "PLACEHOLDER(copy) Your {card} lacks {features} with driver {}. Driver {} or newer \
                 may bring what's missing; if it doesn't, the card is too old for the game.",
                old.found, old.needed
            ),
            None => FAULT.to_owned(),
        },
        Problem::CardLacks {
            card,
            features,
            old_driver: None,
        } => match features.first() {
            Some(feature) => format!(
                "Your {card} can't run the game: it lacks {}. The game needs a newer graphics \
                 card.",
                feature_name(*feature)
            ),
            None => FAULT.to_owned(),
        },
        Problem::TooLittleVideoMemory {
            card,
            found,
            needed,
        } => format!(
            "Your {card} has {} of video memory, and the game needs {} to start. No setting gets \
             around this.",
            size(*found, Down),
            size(*needed, Up)
        ),
        Problem::TooLittleMemory { found, needed } => format!(
            "This computer has {} of memory (RAM), and the game needs {} to start. No setting \
             gets around this.",
            size(*found, Down),
            size(*needed, Up)
        ),
        Problem::NoWaylandSession => "The sandbox needs a Wayland session. Log out, choose a \
                                      Wayland session on the login screen, and log in again. Or \
                                      turn the sandbox off in More settings, Advanced."
            .to_owned(),
        Problem::MissingProgram { program, package } => missing_program(program, *package),
        Problem::OldProgram {
            program: PYTHON,
            found,
            package,
            ..
        } => {
            let first = format!(
                "Your Python is {found}, and Sixstar needs 3.10 or newer to start the game."
            );
            match package {
                Some(package) => format!("{first} Update the {package} package."),
                // The form for a computer whose package name is unknown.
                None => first,
            }
        }
        Problem::OldProgram {
            program: "pipewire",
            found,
            ..
        } => format!(
            "Your PipeWire is {found}, and the sandbox's sound needs 0.3.52 or newer. Update \
             PipeWire, {TURN_SANDBOX_OFF}"
        ),
        Problem::OldProgram { .. } => FAULT.to_owned(),
        Problem::PlainPulseAudio { .. } => format!(
            "The sandbox needs PipeWire 0.3.52 or newer as your sound system. Install \
             pipewire-pulse in place of PulseAudio, {TURN_SANDBOX_OFF}"
        ),
        Problem::NamespacesForbidden { rule, .. } => {
            let fix = match rule {
                NamespaceRule::AppArmor => {
                    "Ubuntu allows it only for programs named in AppArmor: the README's Ubuntu \
                     section shows the command and what it costs."
                }
                NamespaceRule::Kernel => {
                    "Allow user namespaces for bubblewrap: the README shows how and what it costs."
                }
            };
            format!("Your system doesn't let Sixstar build its sandbox. {fix}")
        }
        Problem::TooLittleSpace {
            found,
            needed,
            missing,
        } => format!(
            "The first start needs {} on this drive, and {} is free. Free {}, or choose another \
             data folder in More settings.",
            size(*needed, Up),
            size(*found, Down),
            size(*missing, Up)
        ),
        Problem::NvidiaModesetOff => format!(
            "PLACEHOLDER(copy) The sandbox needs NVIDIA's kernel mode setting, which is off. Add \
             nvidia-drm.modeset=1 to the kernel's command line and restart, {TURN_SANDBOX_OFF}"
        ),
        Problem::NvidiaDeviceMissing { node } => format!(
            "PLACEHOLDER(copy) The sandbox needs NVIDIA's device {}, which is missing. Restart the \
             computer, {TURN_SANDBOX_OFF}",
            node.display()
        ),
        Problem::NvidiaDeviceLocked { node } => format!(
            "PLACEHOLDER(copy) The sandbox can't open NVIDIA's device {}, which only a group of \
             users may open. Set the nvidia module's NVreg_DeviceFileMode to 0666 and restart, \
             {TURN_SANDBOX_OFF}",
            node.display()
        ),
        Problem::CardsUnknown { .. } => "Sixstar couldn't ask your graphics drivers about your \
                                         card, so it can't pick a picture setting for it. You can \
                                         still play."
            .to_owned(),
        Problem::UnusedCard {
            maker,
            installed: false,
            package,
            ..
        } => {
            let fix = match package {
                Some(package) => format!("Install the {package} package to use it."),
                // The form for a computer whose package name is unknown.
                None => format!("Install {}'s driver to use it.", maker_name(*maker)),
            };
            format!(
                "The game will run on your processor's built-in graphics, because your {} has no \
                 driver. {fix}",
                card_of(*maker)
            )
        }
        Problem::UnusedCard {
            maker,
            installed: true,
            ..
        } => format!(
            "The game will run on your processor's built-in graphics, because your {}'s driver \
             isn't running yet. Restart the computer to use it.",
            card_of(*maker)
        ),
        // Only vkd3d-proton's own floors reach it: Mesa 26.1 for AMD and 595 for NVIDIA.
        Problem::OldGraphicsDriver(old) => format!(
            "PLACEHOLDER(copy) Your graphics driver is {}, and vkd3d-proton, which draws the game, \
             recommends {} or newer. You can still play.",
            old.found, old.needed
        ),
        Problem::PartialRayTracing { card } => format!(
            "Your {card} does only part of the game's ray tracing, so places with indirect light \
             look dark. You can still play."
        ),
        Problem::LowVideoMemory {
            card,
            found,
            recommended,
        } => format!(
            "Your {card} has {} of video memory, and the game runs best with {}. Sixstar picked a \
             lighter picture setting for it.",
            size(*found, Down),
            size(*recommended, Up)
        ),
        Problem::LowMemory { found, tight } => format!(
            "This computer has {} of memory, and the game runs smoother with more than {}. Close \
             other programs before you play.",
            size(*found, Down),
            size(*tight, Down)
        ),
        Problem::LowSpaceForShaders { left, needed } => format!(
            "After the download {} will be free here, and the game's shaders take up to {}. Free \
             {} more, or the first start may stop when the drive is full.",
            size(*left, Down),
            size(*needed, Up),
            size(needed.saturating_sub(*left), Up)
        ),
        Problem::NoNtsync { old_kernel: true } => {
            "The game runs faster on Linux 6.14 or newer. Install your system's updates to get it."
                .to_owned()
        }
        Problem::NoNtsync { old_kernel: false } => {
            "The game runs faster with ntsync turned on. The README shows how.".to_owned()
        }
        Problem::NoDesktopPortal { package } => no_portal(*package),
        Problem::FaultyNvidiaDriver { found, wanted } => format!(
            "PLACEHOLDER(copy) Your NVIDIA driver is {found}, on which the game crashes and hangs \
             more often. Update to {wanted} or newer."
        ),
        Problem::FullNvidiaShaderCache { folder, size: held } => format!(
            "PLACEHOLDER(copy) NVIDIA's shader cache in {} has grown to {}, and past 4 GB the game \
             stutters again. Delete the folder; the next start builds it anew.",
            folder.display(),
            size(*held, Down)
        ),
        Problem::HdrOnNvidia => "PLACEHOLDER(copy) HDR is untested on NVIDIA cards. Turn it on \
                                 only where your desktop shows HDR."
            .to_owned(),
        Problem::NoVisualCppRuntime { missing } => format!(
            "PLACEHOLDER(copy) Microsoft's Visual C++ runtime is missing ({}). Install the \
             Microsoft Visual C++ 2015-2022 Redistributable (x64).",
            missing.join(", ")
        ),
        Problem::IncompleteLarp { missing } => format!(
            "PLACEHOLDER(copy) larp's folder is missing {missing}. Restore it in Windows Security \
             > Protection history."
        ),
        Problem::CapabilitiesUnknown { card } => format!(
            "PLACEHOLDER(copy) Windows couldn't say whether the {card} has everything the game \
             needs. larp checks again when it starts."
        ),
        Problem::SmallShaderHeap {
            found,
            wanted,
            larp: Some(_),
        } => format!(
            "PLACEHOLDER(copy) NVIDIA's driver gives larp a {found} MB shader heap, which can \
             crash the game after loading. Raise it to {wanted} MB: Windows asks for \
             administrator rights once."
        ),
        Problem::SmallShaderHeap {
            found, larp: None, ..
        } => format!(
            "PLACEHOLDER(copy) NVIDIA's driver gives larp a {found} MB shader heap through \
             another program's profile, which can crash the game after loading."
        ),
        Problem::NotHighPerformance { larp } => format!(
            "PLACEHOLDER(copy) Windows may start the game on the graphics built into the \
             processor. Set {} to High performance in Settings > System > Display > Graphics.",
            larp.display()
        ),
        Problem::PageFileOff => "PLACEHOLDER(copy) Windows has no page file, so the game can run \
                                 out of memory. Set the page file to System managed size."
            .to_owned(),
        Problem::SmallPageFile { maximum, wanted } => format!(
            "PLACEHOLDER(copy) The page file can grow to {}, and the game may need {}. Set it to \
             System managed size.",
            size(*maximum, Down),
            size(*wanted, Up)
        ),
        Problem::PageFileDriveFull { free, wanted } => format!(
            "PLACEHOLDER(copy) The page file's drive has {} free, and the game may need {} there. \
             Free {} more.",
            size(*free, Down),
            size(*wanted, Up),
            size(wanted.saturating_sub(*free), Up)
        ),
        Problem::GpuSchedulingOff => "PLACEHOLDER(copy) DLSS frame generation needs \
                                      Hardware-accelerated GPU scheduling. Turn it on in Settings \
                                      > System > Display > Graphics."
            .to_owned(),
        Problem::OldDriverForDlss { found, wanted } => format!(
            "PLACEHOLDER(copy) Your NVIDIA driver is {found}. Update to {wanted} or newer for \
             DLSS 4 frame generation and fewer driver resets."
        ),
    }
}

/// The sentence of a missing desktop portal. Without the distribution's own package name it names
/// the portal's own one, which every distribution carries.
pub(crate) fn no_portal(package: Option<&str>) -> String {
    format!(
        "Choosing folders in a window needs the {} package. Until it's installed, type the path \
         instead.",
        // The form for a computer whose package name is unknown.
        package.unwrap_or("xdg-desktop-portal")
    )
}

#[cfg(target_os = "linux")]
fn missing_program(program: &str, package: Option<&str>) -> String {
    let (need, fallback) = match program {
        "bwrap" => (
            "The sandbox needs bubblewrap.",
            "Install bubblewrap for your system.".to_owned(),
        ),
        PYTHON => (
            "Sixstar needs Python 3.10 or newer to start the game.",
            "Install Python 3 for your system.".to_owned(),
        ),
        _ if SOUND_PROGRAMS.contains(&program) => {
            return match package {
                Some(package) => {
                    format!("The game's sound needs {program}. Install the {package} package.")
                }
                None => {
                    format!("The game's sound needs {program}. Install {program} for your system.")
                }
            };
        }
        _ => return FAULT.to_owned(),
    };
    match package {
        Some(package) => format!("{need} Install the {package} package."),
        None => format!("{need} {fallback}"),
    }
}

#[cfg(target_os = "linux")]
fn maker_name(maker: Maker) -> &'static str {
    match maker {
        Maker::Amd => "AMD",
        Maker::Nvidia => "NVIDIA",
        Maker::Intel => "Intel",
        Maker::Other => "its maker",
    }
}

/// "AMD card", or "graphics card" for a maker without a name.
#[cfg(target_os = "linux")]
fn card_of(maker: Maker) -> String {
    match maker {
        Maker::Other => "graphics card".to_owned(),
        maker => format!("{} card", maker_name(maker)),
    }
}

/// "mesh shaders and ray tracing"; `None` for none.
#[cfg(target_os = "linux")]
fn feature_names(features: &[Feature]) -> Option<String> {
    let names: Vec<&str> = features.iter().copied().map(feature_name).collect();
    match names.split_last()? {
        (last, []) => Some((*last).to_owned()),
        (last, rest) => Some(format!("{} and {last}", rest.join(", "))),
    }
}

#[cfg(target_os = "linux")]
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
        Stop::Refused(refused) => format!(
            "Sixstar can't pass a path with {} to larp. Rename that folder, or move the game to \
             one without it.",
            character(refused.character)
        ),
        Stop::Missing(_) => {
            format!("This {thing} can't be found any more. Plug in its drive, or choose it again.")
        }
        Stop::Unreadable {
            kind: std::io::ErrorKind::PermissionDenied,
            ..
        } => format!(
            "Sixstar isn't allowed to read this {thing}. Choose another, or allow reading it in \
             its properties."
        ),
        Stop::Unreadable { .. } => format!(
            "Sixstar can't read this {thing}. Check that its drive works, then choose it again."
        ),
        Stop::NotAFolder(_) => {
            "This is a file, not a folder. Choose the folder with the game's files.".to_owned()
        }
        Stop::ExeIsFolder(_) => {
            "This is a folder, not the game's exe. Choose the file that starts the game.".to_owned()
        }
        Stop::ExeIsEmpty(_) => "This file is empty, as if it wasn't copied to the end. Copy it \
                                again, or choose another."
            .to_owned(),
        Stop::NotAProgram(_) => {
            "This file isn't a Windows program. Choose the file that starts the game.".to_owned()
        }
        Stop::Cancelled => return None,
    })
}

fn character(character: Character) -> &'static str {
    match character {
        Character::Quote => "a double quote",
        Character::Percent => "a percent sign",
        Character::LineBreak => "a line break",
    }
}

/// Why the launcher's folders cannot be opened.
pub(crate) fn start_error(error: &StartError, home: Option<&Path>) -> String {
    use crate::engine::state::DataFolderError as Data;
    let choose = "Choose another data folder in More settings.";
    match error {
        StartError::DataFolder(Data::NotAbsolute { .. }) => {
            "The data folder needs a full path, starting with /. Choose it again in More settings."
                .to_owned()
        }
        StartError::DataFolder(Data::NotAFolder { .. }) => {
            format!("The data folder is a file, not a folder. {choose}")
        }
        // D3.
        StartError::DataFolder(
            Data::IsGameFolder { .. }
            | Data::InsideGameFolder { .. }
            | Data::ContainsGameFolder { .. },
        ) => format!(
            "Sixstar keeps its files apart from the game's, so the data folder can't be in or \
             around the game folder. {choose}"
        ),
        // J5.
        StartError::DataFolder(Data::ContainsGameExe { .. }) => GAME_IN_DATA_FOLDER.to_owned(),
        // No row of window-sentences covers a data folder in the place of the game exe itself: rare.
        StartError::DataFolder(Data::InsideGameExe { .. }) => FAULT.to_owned(),
        StartError::DataFolder(Data::OverlapsConfigFolder { .. }) => {
            format!("The data folder can't hold Sixstar's settings or lie inside them. {choose}")
        }
        StartError::DataFolder(Data::NotWritable { .. }) => "Sixstar isn't allowed to write to \
                                                              the data folder. Choose another one \
                                                              in More settings."
            .to_owned(),
        StartError::DataFolder(Data::NoLinks { path }) => format!(
            "PLACEHOLDER(copy) The data folder {} is on a drive that can't make links, such as a \
             FAT or exFAT drive: downloads can't unpack there. Choose another data folder in More \
             settings.",
            shown_path(path, home)
        ),
        StartError::DataFolder(Data::Io { .. }) => "Sixstar can't open its data folder. Check \
                                                    that its drive is plugged in, or choose \
                                                    another one in More settings."
            .to_owned(),
        StartError::ConfigFolder { path, .. } => format!(
            "Sixstar can't open its settings folder {}. Check that your user owns it.",
            shown_path(path, home)
        ),
        StartError::ConfigInUse { .. } | StartError::DataInUse { .. } => "Sixstar is already \
                                                                          open. Switch to that \
                                                                          window, or close it and \
                                                                          open Sixstar again."
            .to_owned(),
        // W1's line for the slots, which the window shows before it judges anything.
        StartError::GameNotChosen => {
            "Choose your game folder or the exe. The other one is found for you.".to_owned()
        }
        // D14.
        StartError::Unrecorded(_) => {
            "Sixstar couldn't save the data folder you chose. Check that the drive isn't full."
                .to_owned()
        }
    }
}

/// J5: the game's files lie inside the data folder.
pub(crate) const GAME_IN_DATA_FOLDER: &str = "The game's files lie inside Sixstar's data folder. \
                                              Move the game elsewhere, or choose another data \
                                              folder in More settings.";

pub(crate) fn folder_error(error: &FolderError) -> String {
    match error {
        FolderError::NoHome { .. } => {
            "Sixstar can't find your home folder. Start it from your desktop's menu.".to_owned()
        }
        FolderError::WindowsVariable { folder, .. } | FolderError::HomeVariable { folder, .. } => {
            let what = if *folder == "config" {
                "settings"
            } else {
                folder
            };
            format!(
                "PLACEHOLDER(copy) Sixstar can't find its {what} folder. Start it from your \
                 desktop's menu."
            )
        }
    }
}

/// The settings that could not be read and were replaced by the recommended ones.
pub(crate) fn recovered(recovered: &Recovered, home: Option<&Path>) -> String {
    let kept = recovered
        .kept_as
        .as_deref()
        .map(|kept| shown_path(kept, home));
    match (&recovered.reason, kept) {
        (Unreadable::Version(_), Some(kept)) => format!(
            "Your settings come from a newer Sixstar, so this one started with the recommended \
             ones. The newer file is kept as {kept}."
        ),
        (Unreadable::Version(_), None) => "Your settings come from a newer Sixstar, so this one \
                                           started with the recommended ones."
            .to_owned(),
        (Unreadable::Io(_) | Unreadable::Format(_), Some(kept)) => format!(
            "Your settings couldn't be read, so Sixstar started with the recommended ones. The \
             old file is kept as {kept}."
        ),
        (Unreadable::Io(_) | Unreadable::Format(_), None) => "Your settings couldn't be read, so \
                                                              Sixstar started with the \
                                                              recommended ones."
            .to_owned(),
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

/// Beside Play while an extra folder says why the sandbox would refuse it.
#[cfg(target_os = "linux")]
pub(crate) const EXTRA_FOLDER_TO_FIX: &str = "An extra folder needs fixing in More settings.";

/// Why the sandbox would refuse an extra folder, beside it on the Folders page. `home` and
/// `config` are the folders the sandbox was told to keep from the game.
#[cfg(target_os = "linux")]
pub(crate) fn extra_folder(error: &sandbox::Error, home: &Path, config: &Path) -> String {
    use sandbox::Error;
    let shown = |path: &Path| path.to_string_lossy().into_owned();
    match error {
        Error::NotAFullPath(path) => format!(
            "Extra folders need a full path, starting with /. Choose {} again.",
            shown(path)
        ),
        Error::Missing(path) => format!(
            "The extra folder {} can't be found. Plug in its drive, or remove it from the list.",
            shown(path)
        ),
        Error::Unreadable { path, .. } => format!(
            "Sixstar can't open the extra folder {}. Check that you may read it, or remove it \
             from the list.",
            shown(path)
        ),
        Error::Protected { folder, protected } => {
            let what = if protected == home {
                "your whole home folder"
            } else if protected == config {
                "Sixstar's settings"
            } else {
                "system files"
            };
            format!(
                "The extra folder {} would show the game {what}, which the sandbox keeps from it. \
                 Choose a folder further down.",
                shown(folder)
            )
        }
        Error::Overlap { folder, other } => format!(
            "The writable folder {} overlaps {}. Make it read-only, or choose folders that don't \
             lie in each other.",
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
            "GE-Proton {} needs an older runtime Sixstar doesn't set up. Pick GE-Proton 11 or \
             newer.",
            name.strip_prefix("GE-Proton").unwrap_or(name)
        )),
        SetupError::ProtonGone { .. } => Some(format!(
            "The Proton you picked, {name}, can't be found any more. Pick another in More \
             settings."
        )),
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

/// A variable the table of settings does not take, beside the field it was typed into.
pub(crate) fn refused_variable(name: &str) -> String {
    format!("The game may not get the variable {name}. Remove it on the Proton page.")
}

/// R15: a start beside a game of the same data folder.
pub(crate) const ALREADY_RUNNING: &str = "The game is already running. Stop it first.";
/// D9: the window opened while a start from outside it runs the game.
pub(crate) const RUNNING_ELSEWHERE: &str = "The game is running from another program, such as \
                                            Lutris or Steam. Close it there to use this window.";
/// B12: the desktop gave the game's window the plain connection.
pub(crate) const PLAIN_WINDOW: &str = "Your desktop can't limit the game's window, so the game \
                                       could read the clipboard or record the screen.";
/// B16, while the Controllers switch is on in the sandbox.
pub(crate) const PLUG_IN_FIRST: &str = "Plug in your controller before you press Play: the game \
                                        won't see one plugged in later.";
/// A5.
pub(crate) const NO_SPEAKERS: &str = "The game's sound can't reach your speakers. Check that your \
                                      desktop's sound works; the game plays on.";
/// A6.
pub(crate) const NO_MICROPHONE: &str = "The game can't hear you: Sixstar couldn't open your \
                                        microphone. Check your desktop's sound settings.";
/// G21: the reset of the Windows folder makes it anew.
pub(crate) const WINDOWS_FOLDER: &str = "Setting up the game's Windows folder.";
// PLACEHOLDER(copy): a start refused while Wine's settings window is open; no row of
// `window-sentences.md` covers it.
pub(crate) const WINECFG_OPEN: &str = "winecfg is open. Close it to play.";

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
        // PLACEHOLDER(copy): the step of a build whose name nobody knows.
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
#[cfg(target_os = "linux")]
pub(crate) fn build_step(name: &str, version: &str) -> String {
    match (name.is_empty(), version.is_empty()) {
        (true, _) => part_label(setup::Part::Build).to_owned(),
        (false, true) => name.to_owned(),
        (false, false) => format!("{name} {version}"),
    }
}

/// The name of larp's official release on its card, beside the builds the signed list names.
// PLACEHOLDER(copy): the name of larp's own release on its card.
pub(crate) const OFFICIAL_BUILD: &str = "larp (official)";
// PLACEHOLDER(copy): the line under the name of larp's own release on the Builds page.
pub(crate) const OFFICIAL_LINE: &str = "Checked against Sixstar's signed list.";
// PLACEHOLDER(copy): a build's state on its card, without a version.
pub(crate) const NOT_INSTALLED: &str = "Not installed";

/// A build's version and whether it is on the computer, as its card says them.
pub(crate) fn build_state(version: Option<&str>, installed: bool) -> String {
    // PLACEHOLDER(copy): a build's state on its card.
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

/// The same with the newer release its maker offers, on the Builds page.
pub(crate) fn build_state_with_offer(state: &str, offer: &str) -> String {
    // PLACEHOLDER(copy): a build's state with the newer release on offer.
    format!("{state} · {offer} available")
}

/// INSTALL or UPDATE of a build's release with the size it downloads, when its size is known.
pub(crate) fn build_install(update: bool, size: Option<u64>) -> String {
    // PLACEHOLDER(copy): the button that installs or updates a build.
    let action = if update { "UPDATE" } else { "INSTALL" };
    match size {
        Some(size) => format!("{action} {}", size_of_download(size)),
        None => action.to_owned(),
    }
}

/// What a screen reader calls INSTALL or UPDATE of the build `name`.
pub(crate) fn build_install_name(update: bool, name: &str) -> String {
    // PLACEHOLDER(copy): what a screen reader calls the button that installs or updates a build.
    if update {
        format!("Update {name}")
    } else {
        format!("Install {name}")
    }
}

/// What a build's install or removal is doing, under its card.
pub(crate) fn build_work(work: BuildWork) -> String {
    // PLACEHOLDER(copy): what an install or a removal of a build is doing.
    match work {
        BuildWork::LookingUp | BuildWork::Starting => "Checking for updates…".to_owned(),
        BuildWork::Installing(Progress::Active { done, total }) if total > 0 => {
            format!("Downloading: {}%", share_percent(done, total))
        }
        BuildWork::Installing(Progress::Active { done, .. } | Progress::Reconnecting { done }) => {
            format!("Downloading: {}", amount(done))
        }
        BuildWork::Installing(Progress::Checking) => "Checking…".to_owned(),
        BuildWork::Installing(Progress::Unpacking | Progress::Preparing | Progress::Done) => {
            "Unpacking…".to_owned()
        }
        BuildWork::Installing(Progress::Waiting) => "Starting the download…".to_owned(),
        BuildWork::Removing => "Removing…".to_owned(),
    }
}

/// The size a download takes: never less than it is.
fn size_of_download(bytes: u64) -> String {
    size(bytes, Round::Up)
}

// PLACEHOLDER(copy): why builds can't be installed, updated, removed or checked while the game
// runs.
#[cfg(target_os = "linux")]
pub(crate) const BUILDS_WHILE_PLAYING: &str = "Builds can't change while the game is running.";
// PLACEHOLDER(copy): the same while Play gets the game ready, or a reset or winecfg runs.
#[cfg(target_os = "linux")]
pub(crate) const BUILDS_WHILE_SETTING_UP: &str =
    "Builds can't change while the game is getting ready.";
// PLACEHOLDER(copy): beside Play while a build is installed or removed.
#[cfg(target_os = "linux")]
pub(crate) const BUILD_WORK_UNDERWAY: &str = "A build is being installed or removed.";
// PLACEHOLDER(copy): on the card of the chosen build that the signed list no longer names.
#[cfg(target_os = "linux")]
pub(crate) const BUILD_NOT_LISTED: &str = "This build is no longer offered. Pick another one.";
// PLACEHOLDER(copy): a build's look-up, install or removal failed.
#[cfg(target_os = "linux")]
pub(crate) const BUILD_FAULT: &str =
    "A build step failed. Open Logs, and send the report from there.";

/// Play refused: the chosen build is not installed, or its files are gone.
#[cfg(target_os = "linux")]
pub(crate) fn build_not_installed(name: &str) -> String {
    // PLACEHOLDER(copy): Play refused because the chosen build isn't installed.
    format!("{name} isn't installed. Install it on the Builds page, or pick another build.")
}

/// The host of an address, for a sentence that names where a download comes from.
#[cfg(target_os = "linux")]
fn host_of(address: &str) -> Option<String> {
    let address = reqwest::Url::parse(address).ok()?;
    address.host_str().map(str::to_owned)
}

/// Why the look-up of the build `name` found nothing to offer, under its card. A release refused
/// for its downloads names itself and its build as the engine read them.
#[cfg(target_os = "linux")]
pub(crate) fn lookup_error(error: &LookupError, name: &str) -> String {
    // PLACEHOLDER(copy): a build's look-up failed.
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
        LookupError::Status { address, .. }
        | LookupError::Slow { address, .. }
        | LookupError::Unreadable { address, .. } => from(address, |host| {
            format!("{host} didn't answer properly. Try again later.")
        }),
        LookupError::NoRelease { .. } => format!("{name} has no release to install yet."),
        LookupError::Cancelled
        | LookupError::Repository { .. }
        | LookupError::BadVersion { .. } => BUILD_FAULT.to_owned(),
    }
}

/// Why the install of the build `name` failed, under its card; the version before stays.
#[cfg(target_os = "linux")]
pub(crate) fn install_error(error: &InstallError, name: &str) -> String {
    // PLACEHOLDER(copy): a build's install or update failed.
    let full =
        || format!("The drive filled up while getting {name}. Free some space, then try again.");
    match error {
        InstallError::Busy => BUILD_BUSY.to_owned(),
        InstallError::Fetch {
            version, source, ..
        } => match source.as_ref() {
            FetchError::NoConnection { address, .. } => host_of(address).map_or_else(
                || BUILD_FAULT.to_owned(),
                |host| format!("{host} is unreachable. Check your network."),
            ),
            FetchError::Cut { .. } => {
                format!("The download of {name} broke off. Install it again to go on.")
            }
            FetchError::Status { address, .. } => host_of(address).map_or_else(
                || BUILD_FAULT.to_owned(),
                |host| format!("{host} won't send {name} right now. Try again later."),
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
            FetchError::Archive { .. } => format!("{name} {version} can't be unpacked."),
            FetchError::File { .. } => DATA_FOLDER_UNWRITABLE.to_owned(),
            FetchError::Cancelled
            | FetchError::Busy { .. }
            | FetchError::WrongSize { .. }
            | FetchError::WrongSha256 { .. }
            | FetchError::NotHttps { .. }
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
        InstallError::DiskFull { .. } => full(),
        InstallError::File { source, .. }
            if matches!(
                source.kind(),
                std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded
            ) =>
        {
            full()
        }
        InstallError::File { .. } => DATA_FOLDER_UNWRITABLE.to_owned(),
        InstallError::Cancelled | InstallError::BadId { .. } => BUILD_FAULT.to_owned(),
    }
}

/// Why the removal of the build `name` failed, under its card.
#[cfg(target_os = "linux")]
pub(crate) fn remove_error(error: &InstallError, name: &str) -> String {
    // PLACEHOLDER(copy): a build's removal failed.
    match error {
        InstallError::Busy => BUILD_BUSY.to_owned(),
        InstallError::DiskFull { .. } | InstallError::File { .. } => {
            format!("{name} couldn't be removed completely. Try again.")
        }
        InstallError::Cancelled
        | InstallError::BadId { .. }
        | InstallError::Fetch { .. }
        | InstallError::NoExecutable { .. }
        | InstallError::TwoExecutables { .. } => BUILD_FAULT.to_owned(),
    }
}

// PLACEHOLDER(copy): another install or removal of a build holds the data folder.
#[cfg(target_os = "linux")]
const BUILD_BUSY: &str = "Another build is being installed or removed. Try again once it's done.";

/// G0, above the Getting ready list of a first start; `left` once a rate is known.
pub(crate) fn first_start(total: u64, left: Option<std::time::Duration>) -> String {
    let first = format!(
        "The first start downloads {} and then prepares the game's shaders for 10 to 30 minutes.",
        size(total, Round::Up)
    );
    match left.map(|left| left.as_secs().div_ceil(60).max(1)) {
        Some(1) => format!("{first} About 1 minute left."),
        Some(minutes) => format!("{first} About {minutes} minutes left."),
        None => first,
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
    format!("The Windows folder is new. Kept: {kept}.")
}

/// R21, for each switch the start could not give the game.
#[cfg(target_os = "linux")]
pub(crate) fn withheld(switch: launch::Switch) -> String {
    let what = match switch {
        launch::Switch::Network => "the network",
    };
    format!("This version of Sixstar can't give the game {what} yet.")
}

/// What the window knows when it puts a failed start into words.
#[cfg(target_os = "linux")]
pub(crate) struct Known<'a> {
    pub(crate) home: Option<&'a Path>,
    pub(crate) data_folder: &'a Path,
    /// The extra folders, whose refusal the Folders page explains.
    pub(crate) extra: &'a [std::path::PathBuf],
    /// The system check's last answer, which knows package names and the namespace rule.
    pub(crate) report: Option<&'a hardware::Report>,
}

/// The sentence for a setup that did not finish: G7 to G20, P1, R19, B1 to B11, and X1 for the
/// rare rest.
#[cfg(target_os = "linux")]
pub(crate) fn setup_error(error: &SetupError, known: &Known<'_>) -> String {
    match error {
        // PLACEHOLDER(copy): nothing was chosen on the way to a start.
        SetupError::Mods(crate::engine::mods::Error::Changed) => {
            "The mod files changed just now. Press Play again.".to_owned()
        }
        SetupError::Mods(error) => mod_error(error),
        SetupError::Cancelled => STOPPED.to_owned(),
        SetupError::Offline { missing, .. } => format!(
            "You're offline, and the first start needs to download {}. Connect to the internet, \
             then press Play.",
            size(*missing, Round::Up)
        ),
        SetupError::Fetch {
            part,
            version,
            source,
        } => fetch_error(*part, version, source),
        SetupError::ProtonGone { path } | SetupError::OtherRuntime { proton: path, .. } => {
            refused_proton(
                error,
                &path
                    .file_name()
                    .map_or_else(|| path.to_string_lossy(), |name| name.to_string_lossy()),
            )
            .unwrap_or_else(|| FAULT.to_owned())
        }
        SetupError::ProtonFailed { .. } => "Proton doesn't start on this computer. Open Logs to \
                                            see why, or pick another Proton in More settings."
            .to_owned(),
        SetupError::Sandbox(error) => sandbox_error(error, known),
        SetupError::NoPython { .. }
        | SetupError::Incomplete { .. }
        | SetupError::NotUnicode { .. }
        | SetupError::DiskFull { .. }
        | SetupError::File { .. } => FAULT.to_owned(),
    }
}

// PLACEHOLDER(copy): each refusal belongs to the mod that caused it.
#[cfg(target_os = "linux")]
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
            "The mod package is incomplete or unsafe."
        }
        Error::Store => {
            "Your list of mods is damaged. Delete the folder tools/.mods in your data folder to \
             play without mods, then add them again."
        }
        Error::Newer => {
            "Your mods were last changed by a newer SixStar. Update this one, or delete the folder \
             tools/.mods in your data folder to play without mods."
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
                "{name} is missing its file {file}. Turn it off, or remove it and add it again."
            );
        }
        Error::Linked(path) => {
            return format!(
                "{} is a link that SixStar doesn't follow. Use the real file or folder instead.",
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
        Error::Download(FetchError::WrongSize { .. } | FetchError::WrongSha256 { .. }) => {
            "The download doesn't match the signed list."
        }
        Error::Download(FetchError::DiskFull { .. } | FetchError::NoSpace { .. }) => {
            "Not enough space for this mod. Free up space and try again."
        }
        Error::Download(FetchError::File { .. }) | Error::File(_) => {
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

/// G7: the person cancelled the downloads.
#[cfg(target_os = "linux")]
const STOPPED: &str = "Stopped. Press Play to go on where it left off.";

/// G7 to G18 for one part's download.
#[cfg(target_os = "linux")]
fn fetch_error(part: setup::Part, version: &str, error: &FetchError) -> String {
    let label = part_label(part);
    let named = part_name(part, version);
    let host = |address: &str| {
        let address = reqwest::Url::parse(address).ok()?;
        address.host_str().map(str::to_owned)
    };
    match error {
        FetchError::Cancelled => STOPPED.to_owned(),
        FetchError::Busy { .. } => {
            format!("Another Sixstar is getting {named}. Close it, or wait until it's done.")
        }
        FetchError::NoConnection { address, .. } => host(address).map_or_else(
            || FAULT.to_owned(),
            |host| format!("Sixstar can't reach {host}. Check that you're online, then press Play."),
        ),
        FetchError::Cut { received, size: all, .. } => format!(
            "The download of {label} broke off at {} of {}. Press Play to go on from there.",
            size(*received, Round::Down),
            size(*all, Round::Up)
        ),
        FetchError::Status { address, status } => host(address).map_or_else(
            || FAULT.to_owned(),
            |host| match status {
                429 | 500..=599 => {
                    format!("{host} is busy and won't send {label} right now. Try again in a few minutes.")
                }
                _ => format!(
                    "{host} no longer hands out {named}. Check for updates in More settings, then \
                     press Play."
                ),
            },
        ),
        FetchError::WrongSize { address, .. } => host(address).map_or_else(
            || FAULT.to_owned(),
            |host| {
                format!(
                    "{host} sends a different {label} than the one Sixstar trusts, so it wasn't \
                     used. Try again later."
                )
            },
        ),
        FetchError::WrongSha256 { .. } => {
            format!("The download of {label} came out damaged. Press Play to fetch it again.")
        }
        FetchError::NoSpace { missing, .. } => format!(
            "{label} needs {} more space. Free some space, or choose another data folder in More \
             settings.",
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
            "Sixstar can't unpack {named}. Check for updates in More settings, and send a report \
             if it stays."
        ),
        FetchError::File { .. } => DATA_FOLDER_UNWRITABLE.to_owned(),
        FetchError::NotHttps { .. } | FetchError::BadName { .. } | FetchError::NoAddress { .. } => {
            FAULT.to_owned()
        }
    }
}

/// G16.
#[cfg(target_os = "linux")]
fn disk_full(label: &str) -> String {
    format!("The drive filled up while getting {label}. Free some space, then press Play to go on.")
}

/// G18 and J8.
#[cfg(target_os = "linux")]
const DATA_FOLDER_UNWRITABLE: &str = "Sixstar can't write its data folder. Check that its drive \
                                      is plugged in, or choose another data folder in More \
                                      settings.";

/// J1 to J8: the game folder and the exe could not be joined for larp.
#[cfg(target_os = "linux")]
pub(crate) fn join_error(error: &JoinError, game_folder: &Path, known: &Known<'_>) -> String {
    match error {
        JoinError::Refused(refused) => data_folder_character(refused.character),
        JoinError::Original(original) => {
            let (which, game) = if stop_path(original).is_some_and(|path| path == game_folder) {
                (Which::Folder, "game folder")
            } else {
                (Which::Exe, "game exe")
            };
            let thing = match which {
                Which::Folder => "folder",
                Which::Exe => "file",
            };
            stop(original, which).map_or_else(
                || FAULT.to_owned(),
                |sentence| {
                    sentence
                        .replace(&format!("This {thing}"), &format!("The {game}"))
                        .replace(&format!("this {thing}"), &format!("the {game}"))
                },
            )
        }
        JoinError::NoConfig(_) => "The game folder looks empty, as when its drive isn't plugged \
                                   in. Plug in the drive, or choose the folder again."
            .to_owned(),
        JoinError::ExeName(_) => {
            "The game's files name an exe Sixstar can't use. Copy the game folder again.".to_owned()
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
        JoinError::CrossDrive { .. } => "PLACEHOLDER(copy) Sixstar's data folder is on another \
                                         drive than the game's files. Move the data folder to \
                                         the game's drive in Storage, or turn on Developer Mode."
            .to_owned(),
        JoinError::Symlink(_) => "PLACEHOLDER(copy) Windows won't let Sixstar link the game's \
                                  files without Developer Mode or administrator rights. Turn on \
                                  Developer Mode, then press Play."
            .to_owned(),
        JoinError::Unusable {
            kind: std::io::ErrorKind::StorageFull,
            ..
        } => "The drive with Sixstar's data folder is full. Free some space, then press Play."
            .to_owned(),
        JoinError::Unusable { .. } => DATA_FOLDER_UNWRITABLE.to_owned(),
    }
}

/// J1: a character larp's start cannot pass lies in the data folder's path.
#[cfg(target_os = "linux")]
fn data_folder_character(found: Character) -> String {
    format!(
        "Sixstar's data folder has {} in its path, which larp can't take. Choose another data \
         folder in More settings.",
        character(found)
    )
}

/// J6.
#[cfg(target_os = "linux")]
fn in_the_way(folder: &Path, home: Option<&Path>) -> String {
    format!(
        "Files Sixstar didn't make are in the way in {}. Move them out, then press Play.",
        shown_path(folder, home)
    )
}

/// The path a search's stop names, where it names one.
#[cfg(target_os = "linux")]
fn stop_path(stop: &Stop) -> Option<&Path> {
    match stop {
        Stop::Refused(refused) => Some(&refused.path),
        Stop::Missing(path)
        | Stop::NotAFolder(path)
        | Stop::ExeIsFolder(path)
        | Stop::ExeIsEmpty(path)
        | Stop::NotAProgram(path)
        | Stop::Unreadable { path, .. } => Some(path),
        Stop::Cancelled => None,
    }
}

/// D12: the run log could not be made.
#[cfg(target_os = "linux")]
pub(crate) fn log_error(error: &LogError) -> String {
    match error {
        LogError::Folder { .. } | LogError::File { .. } => {
            "Sixstar can't write the game's log, so a crash couldn't be explained. Free some \
             space, or choose another data folder in More settings."
                .to_owned()
        }
        LogError::Remove { .. } => FAULT.to_owned(),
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
        launch::PlanError::NotUnicode { .. }
        | launch::PlanError::Colon { .. }
        | launch::PlanError::Setting(_) => FAULT.to_owned(),
    }
}

/// R15, B1 to B11 and A1 to A4 for a game that did not start.
#[cfg(target_os = "linux")]
pub(crate) fn game_error(error: &launch::StartError, known: &Known<'_>) -> String {
    match error {
        launch::StartError::AlreadyRunning => ALREADY_RUNNING.to_owned(),
        launch::StartError::Sandbox(error) => sandbox_error(error, known),
        launch::StartError::Sound(error) => sound_error(error),
        launch::StartError::Tools(error) => mod_error(error),
        launch::StartError::File { .. } | launch::StartError::Start(_) => FAULT.to_owned(),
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
        Error::Protected { folder, .. } if extra(folder) => EXTRA_FOLDER_TO_FIX.to_owned(),
        Error::Overlap { folder, other } if extra(folder) || extra(other) => {
            EXTRA_FOLDER_TO_FIX.to_owned()
        }
        Error::Variable(name) => refused_variable(&name.to_string_lossy()),
        Error::NoWaylandSocket(_) => "Sixstar can't find your Wayland session's window \
                                      connection. Log out and in again, then press Play."
            .to_owned(),
        Error::Setup { .. } => "The sandbox couldn't be set up, so the game wasn't started. Open \
                                Logs to see why."
            .to_owned(),
        Error::Start(_) => "The sandbox couldn't start, so the game wasn't started. Open Logs to \
                            see why."
            .to_owned(),
        Error::Protected { .. }
        | Error::Overlap { .. }
        | Error::NotAFullPath(_)
        | Error::Missing(_)
        | Error::Unreadable { .. }
        | Error::OutputIsATerminal
        | Error::Unwatched => FAULT.to_owned(),
    }
}

/// The line after a game the launcher stopped because a device took the place of a controller the
/// game was given.
#[cfg(target_os = "linux")]
pub(crate) fn breach(breach: &sandbox::Breach) -> &'static str {
    match breach {
        sandbox::Breach::Taken { .. } => {
            "PLACEHOLDER(copy) The game was stopped because a keyboard, mouse or other new device \
             took a controller's place."
        }
        sandbox::Breach::Lost => {
            "PLACEHOLDER(copy) The game was stopped because its controllers could no longer be \
             watched."
        }
    }
}

/// Beside Play while a game runs without the controllers plugged in, because they could not be
/// watched.
#[cfg(target_os = "linux")]
pub(crate) const PADS_UNWATCHED: &str =
    "PLACEHOLDER(copy) The game started without controllers because they couldn't be watched.";

/// A1 to A4.
#[cfg(target_os = "linux")]
fn sound_error(error: &audio::Error) -> String {
    match error {
        audio::Error::Missing(program) => missing_program(program.name(), None),
        audio::Error::Failed(_) | audio::Error::Setup(_) => "The game's sound didn't start, so \
                                                             the game wasn't started. Press Play \
                                                             to try again, and open Logs if it \
                                                             fails again."
            .to_owned(),
        audio::Error::Ended => "The sandbox closed before the game's sound was ready, so the game \
                                wasn't started. Press Play to try again."
            .to_owned(),
        audio::Error::NoAnswer => "The game's sound didn't answer in time, so Sixstar stopped the \
                                   start. Press Play to try again."
            .to_owned(),
    }
}

/// U20 for a list without a larp for this card's maker; the chosen build that cannot start, by its
/// name where the list in use still names it; X1 for a list this launcher cannot use.
#[cfg(target_os = "linux")]
pub(crate) fn files_error(error: &setup::FilesError, maker: Option<Maker>) -> String {
    match (error, maker) {
        (setup::FilesError::NoLarpForCard, Some(maker)) if maker != Maker::Other => format!(
            "larp has no release for {} cards on this system yet.",
            maker_name(maker)
        ),
        (
            setup::FilesError::BuildNotInstalled {
                name: Some(name), ..
            },
            _,
        ) => build_not_installed(name),
        // PLACEHOLDER(copy): Play refused because the chosen build is no longer offered.
        (setup::FilesError::BuildNotInstalled { id, name: None }, _) => {
            format!(
                "{} is no longer offered. Pick another build.",
                printable(id)
            )
        }
        _ => FAULT.to_owned(),
    }
}

/// How a start of the game ended.
pub(crate) fn ending(ending: Ending) -> &'static str {
    match ending {
        Ending::Stopped => "The game was stopped.",
        Ending::Closed => "The game closed normally.",
        Ending::Crashed => "The game stopped by itself.",
    }
}

/// Who says that a profile's setting is right.
pub(crate) fn source(source: Source) -> &'static str {
    match source {
        Source::Larp => "larp's recommendation",
        Source::Measured => "Measured by us",
        Source::Person => "Changed by you",
    }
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

    /// G7 to G20, P1, R19, B1 to B11 and X1, each as `window-sentences.md` gives it.
    #[test]
    fn every_setup_that_did_not_finish_has_its_sentence() {
        let cases = [
            (
                SetupError::Cancelled,
                "Stopped. Press Play to go on where it left off.",
            ),
            (
                fetched(FetchError::Busy {
                    name: "proton".to_owned(),
                    version: "GE-Proton11-17".to_owned(),
                }),
                "Another Sixstar is getting Proton GE-Proton11-17. Close it, or wait until it's \
                 done.",
            ),
            (
                fetched(FetchError::NoConnection {
                    address: address(),
                    detail: String::new(),
                }),
                "Sixstar can't reach github.com. Check that you're online, then press Play.",
            ),
            (
                fetched(FetchError::Cut {
                    address: address(),
                    received: 300 << 20,
                    size: 571 << 20,
                    detail: String::new(),
                }),
                "The download of Proton broke off at 300\u{a0}MB of 571\u{a0}MB. Press Play to go \
                 on from there.",
            ),
            (
                fetched(FetchError::Status {
                    address: address(),
                    status: 503,
                }),
                "github.com is busy and won't send Proton right now. Try again in a few minutes.",
            ),
            (
                fetched(FetchError::Status {
                    address: address(),
                    status: 404,
                }),
                "github.com no longer hands out Proton GE-Proton11-17. Check for updates in More \
                 settings, then press Play.",
            ),
            (
                fetched(FetchError::WrongSize {
                    address: address(),
                    expected: 1,
                    found: Some(2),
                }),
                "github.com sends a different Proton than the one Sixstar trusts, so it wasn't \
                 used. Try again later.",
            ),
            (
                fetched(FetchError::WrongSha256 {
                    address: address(),
                    expected: crate::engine::fetch::Sha256::from([0; 32]),
                    found: crate::engine::fetch::Sha256::from([1; 32]),
                }),
                "The download of Proton came out damaged. Press Play to fetch it again.",
            ),
            (
                fetched(FetchError::NoSpace {
                    path: PathBuf::from("/data"),
                    missing: 2 * GIB + GIB / 2,
                }),
                "Proton needs 2.5\u{a0}GB more space. Free some space, or choose another data \
                 folder in More settings.",
            ),
            (
                fetched(FetchError::DiskFull {
                    path: PathBuf::from("/data"),
                }),
                "The drive filled up while getting Proton. Free some space, then press Play to \
                 go on.",
            ),
            (
                fetched(FetchError::Archive {
                    name: "proton".to_owned(),
                    version: "GE-Proton11-17".to_owned(),
                    reason: crate::engine::fetch::ArchiveError::Empty,
                }),
                "Sixstar can't unpack Proton GE-Proton11-17. Check for updates in More settings, \
                 and send a report if it stays.",
            ),
            (
                fetched(FetchError::File {
                    path: PathBuf::from("/data"),
                    source: std::io::ErrorKind::PermissionDenied.into(),
                }),
                "Sixstar can't write its data folder. Check that its drive is plugged in, or \
                 choose another data folder in More settings.",
            ),
            (
                SetupError::Offline {
                    missing: 919_731_090,
                    source: FetchError::NoConnection {
                        address: address(),
                        detail: String::new(),
                    },
                },
                "You're offline, and the first start needs to download 878\u{a0}MB. Connect to \
                 the internet, then press Play.",
            ),
            (
                SetupError::ProtonFailed {
                    log: PathBuf::from("/data/logs/sixstar-setup.log"),
                    status: Some(1),
                    last_lines: Vec::new(),
                },
                "Proton doesn't start on this computer. Open Logs to see why, or pick another \
                 Proton in More settings.",
            ),
            (
                SetupError::OtherRuntime {
                    proton: PathBuf::from(
                        "/home/person/.steam/root/compatibilitytools.d/GE-Proton9-20",
                    ),
                    appid: None,
                },
                "GE-Proton 9-20 needs an older runtime Sixstar doesn't set up. Pick GE-Proton 11 \
                 or newer.",
            ),
            (
                SetupError::ProtonGone {
                    path: PathBuf::from(
                        "/home/person/.steam/root/compatibilitytools.d/GE-Proton11-3",
                    ),
                },
                "The Proton you picked, GE-Proton11-3, can't be found any more. Pick another in \
                 More settings.",
            ),
            (
                SetupError::Sandbox(sandbox::Error::Setup {
                    message: String::new(),
                }),
                "The sandbox couldn't be set up, so the game wasn't started. Open Logs to see \
                 why.",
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
                "Sixstar's data folder has a percent sign in its path, which larp can't take. \
                 Choose another data folder in More settings."
                    .to_owned(),
            ),
            (
                JoinError::Original(Stop::Missing(game.to_owned())),
                "The game folder can't be found any more. Plug in its drive, or choose it again."
                    .to_owned(),
            ),
            (
                JoinError::Original(Stop::ExeIsEmpty(game.join("game.exe"))),
                "The game exe is empty, as if it wasn't copied to the end. Copy it again, or \
                 choose another."
                    .to_owned(),
            ),
            (
                JoinError::NoConfig(game.to_owned()),
                "The game folder looks empty, as when its drive isn't plugged in. Plug in the \
                 drive, or choose the folder again."
                    .to_owned(),
            ),
            (
                JoinError::ExeName("a/b".to_owned()),
                "The game's files name an exe Sixstar can't use. Copy the game folder again."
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
                "Files Sixstar didn't make are in the way in ~/.local/share/sixstar/game. Move \
                 them out, then press Play."
                    .to_owned(),
            ),
            (
                JoinError::InTheWay(vec![joined.join("a"), joined.join("b/c")]),
                "Files Sixstar didn't make are in the way in ~/.local/share/sixstar/game/joined. \
                 Move them out, then press Play."
                    .to_owned(),
            ),
            (
                JoinError::CrossDrive {
                    folder: joined.clone(),
                    original: game.to_owned(),
                },
                "PLACEHOLDER(copy) Sixstar's data folder is on another drive than the game's \
                 files. Move the data folder to the game's drive in Storage, or turn on \
                 Developer Mode."
                    .to_owned(),
            ),
            (
                JoinError::Symlink(joined.clone()),
                "PLACEHOLDER(copy) Windows won't let Sixstar link the game's files without \
                 Developer Mode or administrator rights. Turn on Developer Mode, then press Play."
                    .to_owned(),
            ),
            (
                JoinError::Unusable {
                    path: joined.clone(),
                    kind: std::io::ErrorKind::StorageFull,
                },
                "The drive with Sixstar's data folder is full. Free some space, then press Play."
                    .to_owned(),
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
                "The sandbox needs bubblewrap. Install bubblewrap for your system.".to_owned(),
            ),
            (
                sandboxed(sandbox::Error::NamespacesForbidden {
                    message: String::new(),
                }),
                "Your system doesn't let Sixstar build its sandbox. Allow user namespaces for \
                 bubblewrap: the README shows how and what it costs."
                    .to_owned(),
            ),
            (
                sandboxed(sandbox::Error::Missing(extra[0].clone())),
                EXTRA_FOLDER_TO_FIX.to_owned(),
            ),
            (
                sandboxed(sandbox::Error::Missing(PathBuf::from("/data/tools"))),
                FAULT.to_owned(),
            ),
            (
                sandboxed(sandbox::Error::Variable("LD_PRELOAD".into())),
                "The game may not get the variable LD_PRELOAD. Remove it on the Proton page."
                    .to_owned(),
            ),
            (
                sandboxed(sandbox::Error::NoWaylandSocket(PathBuf::from(
                    "/run/wayland-0",
                ))),
                "Sixstar can't find your Wayland session's window connection. Log out and in \
                 again, then press Play."
                    .to_owned(),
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
                "The sandbox couldn't start, so the game wasn't started. Open Logs to see why."
                    .to_owned(),
            ),
            (
                sound(audio::Error::Missing(audio::Program::PipeWire)),
                "The game's sound needs pipewire. Install pipewire for your system.".to_owned(),
            ),
            (
                sound(audio::Error::Ended),
                "The sandbox closed before the game's sound was ready, so the game wasn't \
                 started. Press Play to try again."
                    .to_owned(),
            ),
            (
                sound(audio::Error::NoAnswer),
                "The game's sound didn't answer in time, so Sixstar stopped the start. Press Play \
                 to try again."
                    .to_owned(),
            ),
            (
                sound(audio::Error::Setup(std::io::ErrorKind::Other.into())),
                "The game's sound didn't start, so the game wasn't started. Press Play to try \
                 again, and open Logs if it fails again."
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
            "Sixstar keeps its files apart from the game's, so the data folder can't be in or \
             around the game folder. Choose another data folder in More settings."
        );
        assert_eq!(
            plan_error(&launch::PlanError::NoWaylandSession, &known),
            "The sandbox needs a Wayland session. Log out, choose a Wayland session on the login \
             screen, and log in again. Or turn the sandbox off in More settings, Advanced."
        );
        assert_eq!(
            plan_error(
                &launch::PlanError::Refused(Refused {
                    path: PathBuf::from("/mnt/games/100% game"),
                    character: Character::Percent,
                }),
                &known
            ),
            "Sixstar can't pass a path with a percent sign to larp. Rename that folder, or move \
             the game to one without it."
        );
        assert_eq!(
            log_error(&LogError::File {
                path: PathBuf::from("/data/logs/sixstar-run-000001.log"),
                source: std::io::ErrorKind::StorageFull.into(),
            }),
            "Sixstar can't write the game's log, so a crash couldn't be explained. Free some \
             space, or choose another data folder in More settings."
        );
        assert_eq!(
            files_error(&setup::FilesError::NoLarpForCard, Some(Maker::Intel)),
            "larp has no release for Intel cards on this system yet."
        );
        assert_eq!(
            files_error(&setup::FilesError::NoRuntime, Some(Maker::Amd)),
            FAULT
        );
    }

    /// G0 with the minutes left once known, R18 and R21.
    #[test]
    fn the_first_start_a_reset_and_a_withheld_switch_say_their_sentences() {
        assert_eq!(
            first_start(919_731_090, None),
            "The first start downloads 878\u{a0}MB and then prepares the game's shaders for 10 \
             to 30 minutes."
        );
        assert_eq!(
            first_start(3 * GIB, Some(Duration::from_secs(61))),
            "The first start downloads 3.0\u{a0}GB and then prepares the game's shaders for 10 \
             to 30 minutes. About 2 minutes left."
        );
        assert_eq!(
            first_start(3 * GIB, Some(Duration::from_secs(30))),
            "The first start downloads 3.0\u{a0}GB and then prepares the game's shaders for 10 \
             to 30 minutes. About 1 minute left."
        );
        assert_eq!(
            reset_done(&[setup::Kept::Saves]),
            "The Windows folder is new. Kept: saves."
        );
        assert_eq!(
            withheld(launch::Switch::Network),
            "This version of Sixstar can't give the game the network yet."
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
                "PLACEHOLDER(copy) The game was stopped because a keyboard, mouse or other new \
                 device took a controller's place.",
                "PLACEHOLDER(copy) The game was stopped because its controllers could no longer be \
                 watched.",
            ]
        );
        assert_eq!(
            PADS_UNWATCHED,
            "PLACEHOLDER(copy) The game started without controllers because they couldn't be \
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
                "Sixstar can't find a graphics card. The game needs one that can do ray tracing.",
            ),
            (
                Problem::NoVulkanLoader {
                    package: Some("vulkan-icd-loader"),
                },
                "Your system is missing Vulkan, which the game draws with. Install the \
                 vulkan-icd-loader package.",
            ),
            (
                Problem::NoVulkanLoader { package: None },
                "Your system is missing Vulkan, which the game draws with. Install Vulkan support \
                 for your system.",
            ),
            (
                nvidia(false, Some("nvidia-open-dkms"), None),
                "Your NVIDIA card has no driver the game can use. Install the nvidia-open-dkms \
                 package.",
            ),
            (
                nvidia(false, Some("nvidia-open-dkms"), Some("linux-zen-headers")),
                "Your NVIDIA card has no driver the game can use. Install the nvidia-open-dkms \
                 and linux-zen-headers packages.",
            ),
            (
                nvidia(false, None, None),
                "Your NVIDIA card has no driver the game can use. Install NVIDIA's driver for \
                 your system.",
            ),
            (
                Problem::NoGraphicsDriver {
                    maker: Maker::Other,
                    installed: false,
                    package: None,
                    headers: None,
                },
                "Your graphics card has no driver the game can use. Install its maker's driver.",
            ),
            (
                nvidia(true, None, None),
                "Your NVIDIA card's driver is installed but not running yet. Restart the \
                 computer.",
            ),
            (
                Problem::GraphicsDriverCrashed {
                    status: "signal 11".to_owned(),
                },
                "Your graphics driver crashed when Sixstar asked about your card. Restart the \
                 computer, and update the driver if it happens again.",
            ),
            (
                Problem::GraphicsDriverHung {
                    after: Duration::from_secs(10),
                },
                "Your graphics driver didn't answer for 10 seconds. Restart the computer, then \
                 open Sixstar again.",
            ),
            (
                Problem::GraphicsDriverRefused {
                    reason: "VK_ERROR_INITIALIZATION_FAILED".to_owned(),
                },
                "Your graphics driver wouldn't name your cards. Restart the computer, and \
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
                "PLACEHOLDER(copy) Your Radeon RX 7600 lacks ray tracing with driver Mesa 25.0.1. \
                 Driver Mesa 26.1 or newer may bring what's missing; if it doesn't, the card is \
                 too old for the game.",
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
                "PLACEHOLDER(copy) Your Radeon RX 580 Series lacks barycentric shading, mesh \
                 shaders and ray tracing with driver Mesa 25.2.8. Driver Mesa 26.1 or newer may \
                 bring what's missing; if it doesn't, the card is too old for the game.",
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
                "Your Radeon RX 7600 can't run the game: it lacks mesh shaders. The game needs a \
                 newer graphics card.",
            ),
            (
                Problem::TooLittleVideoMemory {
                    card: card(),
                    found: 3 * GIB,
                    needed: 4 * GIB,
                },
                "Your Radeon RX 7600 has 3.0\u{a0}GB of video memory, and the game needs \
                 4.0\u{a0}GB to start. No setting gets around this.",
            ),
            (
                Problem::TooLittleMemory {
                    found: 5 * GIB + GIB / 2 + 1,
                    needed: 8 * GIB,
                },
                "This computer has 5.5\u{a0}GB of memory (RAM), and the game needs 8.0\u{a0}GB \
                 to start. No setting gets around this.",
            ),
            (
                Problem::NoWaylandSession,
                "The sandbox needs a Wayland session. Log out, choose a Wayland session on the \
                 login screen, and log in again. Or turn the sandbox off in More settings, \
                 Advanced.",
            ),
            (
                Problem::MissingProgram {
                    program: "bwrap",
                    package: Some("bubblewrap"),
                },
                "The sandbox needs bubblewrap. Install the bubblewrap package.",
            ),
            (
                Problem::MissingProgram {
                    program: "bwrap",
                    package: None,
                },
                "The sandbox needs bubblewrap. Install bubblewrap for your system.",
            ),
            (
                Problem::MissingProgram {
                    program: "wireplumber",
                    package: Some("wireplumber"),
                },
                "The game's sound needs wireplumber. Install the wireplumber package.",
            ),
            (
                Problem::MissingProgram {
                    program: "pactl",
                    package: None,
                },
                "The game's sound needs pactl. Install pactl for your system.",
            ),
            (
                Problem::MissingProgram {
                    program: "python3",
                    package: Some("python"),
                },
                "Sixstar needs Python 3.10 or newer to start the game. Install the python \
                 package.",
            ),
            (
                Problem::MissingProgram {
                    program: "python3",
                    package: None,
                },
                "Sixstar needs Python 3.10 or newer to start the game. Install Python 3 for your \
                 system.",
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
                "Your Python is 3.9.2, and Sixstar needs 3.10 or newer to start the game. Update \
                 the python3 package.",
            ),
            (
                Problem::OldProgram {
                    program: "pipewire",
                    found: "0.3.48".to_owned(),
                    needed: "0.3.52",
                    package: Some("pipewire"),
                },
                "Your PipeWire is 0.3.48, and the sandbox's sound needs 0.3.52 or newer. Update \
                 PipeWire, or turn the sandbox off in More settings, Advanced.",
            ),
            (
                Problem::PlainPulseAudio {
                    package: Some("pipewire-pulse"),
                },
                "The sandbox needs PipeWire 0.3.52 or newer as your sound system. Install \
                 pipewire-pulse in place of PulseAudio, or turn the sandbox off in More \
                 settings, Advanced.",
            ),
            (
                Problem::NamespacesForbidden {
                    message: "bwrap: No permissions".to_owned(),
                    rule: NamespaceRule::Kernel,
                },
                "Your system doesn't let Sixstar build its sandbox. Allow user namespaces for \
                 bubblewrap: the README shows how and what it costs.",
            ),
            (
                Problem::TooLittleSpace {
                    found: 12 * GIB,
                    needed: 15 * GIB,
                    missing: 3 * GIB,
                },
                "The first start needs 15.0\u{a0}GB on this drive, and 12.0\u{a0}GB is free. \
                 Free 3.0\u{a0}GB, or choose another data folder in More settings.",
            ),
            (
                Problem::CardsUnknown {
                    reason: "no answer".to_owned(),
                },
                "Sixstar couldn't ask your graphics drivers about your card, so it can't pick a \
                 picture setting for it. You can still play.",
            ),
            (
                Problem::UnusedCard {
                    maker: Maker::Amd,
                    installed: false,
                    package: Some("vulkan-radeon"),
                    headers: None,
                },
                "The game will run on your processor's built-in graphics, because your AMD card \
                 has no driver. Install the vulkan-radeon package to use it.",
            ),
            (
                Problem::UnusedCard {
                    maker: Maker::Amd,
                    installed: true,
                    package: None,
                    headers: None,
                },
                "The game will run on your processor's built-in graphics, because your AMD \
                 card's driver isn't running yet. Restart the computer to use it.",
            ),
            (
                Problem::OldGraphicsDriver(OldDriver {
                    found: "590.12".to_owned(),
                    needed: "595",
                }),
                "PLACEHOLDER(copy) Your graphics driver is 590.12, and vkd3d-proton, which draws \
                 the game, recommends 595 or newer. You can still play.",
            ),
            (
                Problem::OldGraphicsDriver(OldDriver {
                    found: "Mesa 25.2.8".to_owned(),
                    needed: "Mesa 26.1",
                }),
                "PLACEHOLDER(copy) Your graphics driver is Mesa 25.2.8, and vkd3d-proton, which \
                 draws the game, recommends Mesa 26.1 or newer. You can still play.",
            ),
            (
                Problem::NvidiaModesetOff,
                "PLACEHOLDER(copy) The sandbox needs NVIDIA's kernel mode setting, which is off. \
                 Add nvidia-drm.modeset=1 to the kernel's command line and restart, or turn the \
                 sandbox off in More settings, Advanced.",
            ),
            (
                Problem::NvidiaDeviceMissing {
                    node: PathBuf::from("/dev/nvidia-uvm"),
                },
                "PLACEHOLDER(copy) The sandbox needs NVIDIA's device /dev/nvidia-uvm, which is \
                 missing. Restart the computer, or turn the sandbox off in More settings, \
                 Advanced.",
            ),
            (
                Problem::NvidiaDeviceLocked {
                    node: PathBuf::from("/dev/nvidia0"),
                },
                "PLACEHOLDER(copy) The sandbox can't open NVIDIA's device /dev/nvidia0, which only \
                 a group of users may open. Set the nvidia module's NVreg_DeviceFileMode to 0666 \
                 and restart, or turn the sandbox off in More settings, Advanced.",
            ),
            (
                Problem::FaultyNvidiaDriver {
                    found: "595.58.03".to_owned(),
                    wanted: "620.73.04",
                },
                "PLACEHOLDER(copy) Your NVIDIA driver is 595.58.03, on which the game crashes and \
                 hangs more often. Update to 620.73.04 or newer.",
            ),
            (
                Problem::FullNvidiaShaderCache {
                    folder: PathBuf::from("/data/game/cache/gl-shader-cache"),
                    size: 4 * GIB + GIB / 2,
                },
                "PLACEHOLDER(copy) NVIDIA's shader cache in /data/game/cache/gl-shader-cache has \
                 grown to 4.5\u{a0}GB, and past 4 GB the game stutters again. Delete the folder; \
                 the next start builds it anew.",
            ),
            (
                Problem::HdrOnNvidia,
                "PLACEHOLDER(copy) HDR is untested on NVIDIA cards. Turn it on only where your \
                 desktop shows HDR.",
            ),
            (
                Problem::PartialRayTracing { card: card() },
                "Your Radeon RX 7600 does only part of the game's ray tracing, so places with \
                 indirect light look dark. You can still play.",
            ),
            (
                Problem::LowVideoMemory {
                    card: card(),
                    found: 6 * GIB,
                    recommended: 8 * GIB,
                },
                "Your Radeon RX 7600 has 6.0\u{a0}GB of video memory, and the game runs best \
                 with 8.0\u{a0}GB. Sixstar picked a lighter picture setting for it.",
            ),
            (
                Problem::LowMemory {
                    found: 15 * GIB + GIB / 2,
                    tight: 16 * GIB,
                },
                "This computer has 15.5\u{a0}GB of memory, and the game runs smoother with more \
                 than 16.0\u{a0}GB. Close other programs before you play.",
            ),
            (
                Problem::LowSpaceForShaders {
                    left: 512 * (1 << 20),
                    needed: 20 * GIB,
                },
                "After the download 512\u{a0}MB will be free here, and the game's shaders take up \
                 to 20.0\u{a0}GB. Free 19.5\u{a0}GB more, or the first start may stop when the \
                 drive is full.",
            ),
            (
                Problem::NoNtsync { old_kernel: true },
                "The game runs faster on Linux 6.14 or newer. Install your system's updates to \
                 get it.",
            ),
            (
                Problem::NoNtsync { old_kernel: false },
                "The game runs faster with ntsync turned on. The README shows how.",
            ),
            (
                Problem::NoDesktopPortal {
                    package: Some("xdg-desktop-portal-gtk"),
                },
                "Choosing folders in a window needs the xdg-desktop-portal-gtk package. Until \
                 it's installed, type the path instead.",
            ),
        ];
        for (value, sentence) in cases {
            assert_eq!(problem(&value), sentence, "{value:?}");
        }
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
        assert!(
            sentence.contains("mesh shaders and ray tracing"),
            "{sentence}"
        );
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
            "PLACEHOLDER(copy) The data folder ~/data is on a drive that can't make links, such as \
             a FAT or exFAT drive: downloads can't unpack there. Choose another data folder in More \
             settings."
        );
        assert_eq!(
            folder_error(&FolderError::WindowsVariable {
                folder: "data",
                variable: "LOCALAPPDATA"
            }),
            "PLACEHOLDER(copy) Sixstar can't find its data folder. Start it from your desktop's \
             menu."
        );
        assert_eq!(
            folder_error(&FolderError::HomeVariable {
                folder: "config",
                variable: "HOME"
            }),
            "PLACEHOLDER(copy) Sixstar can't find its settings folder. Start it from your \
             desktop's menu."
        );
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
            "Sixstar can't open its settings folder ~/.config/sixstar. Check that your user owns \
             it."
        );
        let recovered = Recovered {
            reason: Unreadable::Version(7),
            kept_as: Some(home.join(".config/sixstar/settings.json.unreadable")),
        };
        assert_eq!(
            super::recovered(&recovered, Some(home)),
            "Your settings come from a newer Sixstar, so this one started with the recommended \
             ones. The newer file is kept as ~/.config/sixstar/settings.json.unreadable."
        );
    }
}
