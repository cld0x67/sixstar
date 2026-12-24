//! What stops the game from starting on this computer, and what makes it run worse than it could.

use std::path::PathBuf;
use std::time::Duration;

use super::cards::{Card, Feature, Maker};
#[cfg(target_os = "linux")]
use super::cards::{CardsError, DriverId, Kind, cards, pick};
#[cfg(target_os = "linux")]
use super::system::{self, Computer, Facts, Installed, NvidiaDevices, Thing, Version};
use crate::engine::list::{Date, Size};
#[cfg(target_os = "linux")]
use crate::engine::sandbox;

const GIB: u64 = 1 << 30;

/// What the sandbox runs to give the game a sound system. Playing it on the desktop needs no
/// program.
pub const SOUND_PROGRAMS: [&str; 5] = [PIPEWIRE, "wireplumber", PIPEWIRE_PULSE, "pactl", "pacat"];
pub(super) const PIPEWIRE: &str = "pipewire";
/// PipeWire's program that takes the place of PulseAudio.
const PIPEWIRE_PULSE: &str = "pipewire-pulse";
/// What umu, which starts the game under Proton, runs in.
pub const PYTHON: &str = "python3";

/// What the game's prepared shaders take on the disk: one full set is 17 GB.
pub const SHADER_SPACE: u64 = 20 * GIB;

/// larp names no smallest amount of memory. These are the smallest cards and computers that people
/// have started it on, counted with what a driver, the firmware and a built-in card take away.
const LEAST_VIDEO_MEMORY: Amount = Amount {
    nominal: 4 * GIB,
    counted: 3 * GIB + GIB / 2,
};
const LEAST_MEMORY: Amount = Amount {
    nominal: 8 * GIB,
    counted: 6 * GIB,
};
/// larp recommends its smaller settings from here on.
const GOOD_VIDEO_MEMORY: Amount = Amount {
    nominal: 8 * GIB,
    counted: 7 * GIB,
};
/// larp calls this and less tight.
const TIGHT_MEMORY: Amount = Amount {
    nominal: 16 * GIB,
    counted: 16 * GIB + GIB / 2,
};

/// What umu, which starts the game under Proton, is written for.
#[cfg(target_os = "linux")]
const OLDEST_PYTHON: ([u32; 3], &str) = ([3, 10, 0], "3.10");
/// The sandbox's sound reaches the launcher through PipeWire's pipe tunnel, which came with it.
#[cfg(target_os = "linux")]
const OLDEST_PIPEWIRE: ([u32; 3], &str) = ([0, 3, 52], "0.3.52");

/// What vkd3d-proton, which draws the game under Proton, asks of each driver.
#[cfg(target_os = "linux")]
const OLDEST_RADV: ([u32; 3], &str) = ([26, 1, 0], "Mesa 26.1");
#[cfg(target_os = "linux")]
const OLDEST_NVIDIA: ([u32; 3], &str) = ([595, 0, 0], "595");
/// vkd3d-proton names no version for Intel. This is the first one with every feature larp needs on
/// the cards that have them.
#[cfg(target_os = "linux")]
const FIRST_ABLE_ANV: ([u32; 3], &str) = ([25, 2, 0], "Mesa 25.2");
/// The first NVIDIA driver after 595.58, 595.99, 610.57 and 615.78, on which larp's players reported
/// crashes and hangs of the game (larp's issues, read 2026-12-11).
#[cfg(target_os = "linux")]
const ADVISED_NVIDIA: ([u32; 3], &str) = ([620, 73, 4], "620.73.04");
/// NVIDIA's driver stops indexing its shader cache past this size, and the game stalls again
/// (larp's `docs/linux.md`).
#[cfg(target_os = "linux")]
const NVIDIA_CACHE_INDEXED: u64 = 4 * GIB;

/// An amount the way it is written on the box, and the least a computer of that size reports.
struct Amount {
    nominal: u64,
    counted: u64,
}

/// The folder of the data folder that takes the downloads.
pub(super) const TOOLS: &str = "tools";

/// The bytes the person can still write where a start puts something.
#[derive(Debug, Clone)]
pub(super) struct Space {
    /// The folder the downloads go to: the data folder, or the one on another drive that its
    /// [`TOOLS`] leads to.
    pub(super) folder: PathBuf,
    /// On the drive of [`TOOLS`]; `None` where nobody could read it.
    pub(super) downloads: Option<u64>,
    /// On the drive of the data folder itself, where that is another one.
    pub(super) shaders: Option<u64>,
}

/// A processor feature that a chosen build can require.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CpuFeature {
    Avx2,
    Bmi1,
    Bmi2,
    Fma,
    Lzcnt,
    Movbe,
    F16c,
    Xsave,
}

/// The x86-64-v3 features that a build made for that baseline needs, as VIctory Bogdy's launcher
/// checks them: AVX2, BMI1, BMI2, FMA, LZCNT, MOVBE, F16C and XSAVE. A build's own documents name
/// its need; larp's official release names none.
pub const X86_64_V3: &[CpuFeature] = &[
    CpuFeature::Avx2,
    CpuFeature::Bmi1,
    CpuFeature::Bmi2,
    CpuFeature::Fma,
    CpuFeature::Lzcnt,
    CpuFeature::Movbe,
    CpuFeature::F16c,
    CpuFeature::Xsave,
];

/// What this start of the game asks of the computer.
#[derive(Debug, Clone)]
pub struct Needs {
    pub sandbox: Sandbox,
    /// The launcher's data folder; it does not have to exist yet.
    pub data_folder: PathBuf,
    /// Bytes still to be downloaded and unpacked into its `tools`, wherever a link leads there.
    pub to_download: u64,
    /// Bytes the game's shaders will still take in the data folder: [`SHADER_SPACE`] before the
    /// first start.
    pub for_shaders: u64,
    /// The processor features the chosen build needs, from the build's own documents; empty where
    /// it names none, as larp's official release does.
    pub cpu_features: &'static [CpuFeature],
    /// The prepared larp folder that Play starts, which holds `bin\larp.exe`, where it lies once a
    /// release is unpacked: the check reads larp's package, the Visual C++ runtime beside it and
    /// its shader heap only then.
    #[cfg(windows)]
    pub larp: Option<PathBuf>,
    /// The Proton page's HDR switch.
    #[cfg(target_os = "linux")]
    pub hdr: bool,
    /// The folder of NVIDIA's own shader cache that the next start uses, below `data_folder`: the
    /// official larp's or a maker build's own.
    #[cfg(target_os = "linux")]
    pub nvidia_shader_cache: PathBuf,
}

/// Whether the game runs in the sandbox, and what a trial of it said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sandbox {
    /// The person turned it off: nothing that only the sandbox needs is asked for.
    Off,
    Works,
    /// Nobody tried.
    Untried,
    BubblewrapMissing,
    /// `message` is what bubblewrap said.
    NamespacesForbidden {
        message: String,
    },
}

#[cfg(target_os = "linux")]
impl Sandbox {
    /// What a trial of the sandbox, [`sandbox::check`], said.
    #[must_use]
    pub fn tried(trial: Result<(), sandbox::Error>) -> Self {
        match trial {
            Ok(()) => Self::Works,
            Err(sandbox::Error::BubblewrapMissing) => Self::BubblewrapMissing,
            Err(sandbox::Error::NamespacesForbidden { message }) => {
                Self::NamespacesForbidden { message }
            }
            // The start names what fails; the check cannot say more than that nobody tried.
            Err(_) => Self::Untried,
        }
    }
}

/// What the check read of the computer besides the card, memory, threads and display. `None` is a
/// value the system did not give; nothing here is guessed from a zero.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SystemFacts {
    /// The processor's name, as Windows names it.
    pub processor: Option<String>,
    /// The processor's physical cores.
    pub cores: Option<u32>,
    /// The picked card's generation, as the presets name it (`rtx40`, `rdna3`, ...).
    pub card_family: Option<&'static str>,
    /// The day the picked card's driver was released.
    pub driver_date: Option<Date>,
    /// Bytes free on the drive the data folder lies on, or would lie on.
    pub disk_free: Option<u64>,
    /// Windows' build number.
    pub windows_build: Option<u32>,
    /// Resizable BAR / Smart Access Memory on the picked card.
    pub rebar: Option<bool>,
    /// Hardware-accelerated GPU scheduling.
    pub hags: Option<bool>,
    /// Windows Game Mode.
    pub game_mode: Option<bool>,
}

#[derive(Debug, Clone)]
pub struct Report {
    /// Every device the drivers know, software included.
    pub cards: Vec<Card>,
    /// The one the game will run on.
    pub card: Option<Card>,
    /// The socket of the person's Wayland session.
    pub wayland: Option<PathBuf>,
    /// The computer's memory (RAM) in bytes, where the system says it.
    pub memory: Option<u64>,
    /// The processor's threads, where the system says them.
    pub threads: Option<u32>,
    /// The display's size in pixels, where the session says it.
    pub display: Option<Size>,
    /// What the check read of the computer besides those facts.
    pub system: SystemFacts,
    /// What has to be fixed first comes first, and everything that blocks comes before advice.
    pub problems: Vec<Problem>,
}

/// A driver too old for larp. Both are versions in the words of the driver's maker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OldDriver {
    pub found: String,
    pub needed: &'static str,
}

/// What keeps bubblewrap from making the sandbox's namespaces, which decides how to allow it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NamespaceRule {
    /// AppArmor lets only the programs it names make them, as Ubuntu sets it up from 24.04.
    AppArmor,
    /// A setting of the kernel, or a rule nobody can read.
    Kernel,
}

/// One thing that is missing or too small. Amounts are bytes; `package` is what the person's
/// distribution calls the package that brings the thing, where that is known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    NoGraphicsCard,
    NoVulkanLoader {
        package: Option<&'static str>,
    },
    /// There is a card, and no driver shows it, or only Mesa's driver for NVIDIA cards does, which
    /// lacks what the card has.
    NoGraphicsDriver {
        maker: Maker,
        /// The driver is there and does not find its card, as after an update without a restart.
        installed: bool,
        package: Option<&'static str>,
        /// The running kernel's headers, which `package` builds its module against, where they
        /// are missing.
        headers: Option<String>,
    },
    GraphicsDriverCrashed {
        status: String,
    },
    GraphicsDriverHung {
        after: Duration,
    },
    GraphicsDriverRefused {
        reason: String,
    },
    CardLacks {
        card: String,
        features: Vec<Feature>,
        /// A newer driver may bring them.
        old_driver: Option<OldDriver>,
    },
    TooLittleVideoMemory {
        card: String,
        found: u64,
        needed: u64,
    },
    TooLittleMemory {
        found: u64,
        needed: u64,
    },
    NoWaylandSession,
    /// The launcher runs inside Flatpak. `steam` identifies Flatpak Steam.
    FlatpakSandbox {
        steam: bool,
    },
    MissingProgram {
        program: &'static str,
        package: Option<&'static str>,
    },
    /// `found` is the version in the program's own words, `needed` the oldest that works.
    OldProgram {
        program: &'static str,
        found: String,
        needed: &'static str,
        package: Option<&'static str>,
    },
    /// PulseAudio's own sound server is installed, and PipeWire's program that takes its place,
    /// which the sandbox's sound runs, is not; `package` brings that program.
    PlainPulseAudio {
        package: Option<&'static str>,
    },
    NamespacesForbidden {
        message: String,
        rule: NamespaceRule,
    },
    /// Too little for what is still to be downloaded.
    TooLittleSpace {
        /// The folder the downloads go to, on the drive that is too full.
        folder: PathBuf,
        found: u64,
        needed: u64,
        missing: u64,
    },
    /// NVIDIA's kernel mode setting is off, which the sandbox's Wayland window on its card needs.
    NvidiaModesetOff,
    /// A device node of NVIDIA's driver that the sandbox gives the game is missing, also after
    /// `nvidia-modprobe` was asked to make it. `node` is its path, `/dev/dri/renderD*` for a render
    /// node of any number.
    NvidiaDeviceMissing {
        node: PathBuf,
    },
    /// This user may not read and write a device node of NVIDIA's driver: neither as its owner, nor
    /// in its group, nor as anyone.
    NvidiaDeviceLocked {
        node: PathBuf,
    },

    /// Nobody could ask the drivers, and that is not the drivers' fault.
    CardsUnknown {
        reason: String,
    },
    /// The game will run on the card built into the processor because no driver shows the other.
    UnusedCard {
        maker: Maker,
        installed: bool,
        package: Option<&'static str>,
        headers: Option<String>,
    },
    OldGraphicsDriver(OldDriver),
    /// Places with indirect light will be dark.
    PartialRayTracing {
        card: String,
    },
    LowVideoMemory {
        card: String,
        found: u64,
        recommended: u64,
    },
    /// larp recommends more than `tight`.
    LowMemory {
        found: u64,
        tight: u64,
    },
    /// What is left after the download may not hold the shaders.
    LowSpaceForShaders {
        left: u64,
        needed: u64,
    },
    /// The game runs faster with it.
    NoNtsync {
        /// The system's kernel is older than 6.14, the first one that has it.
        old_kernel: bool,
    },
    /// Choosing a file or folder in a window needs it; a path can still be typed.
    NoDesktopPortal {
        package: Option<&'static str>,
    },
    /// NVIDIA's driver is at least the one vkd3d-proton asks for and older than `wanted`, the first
    /// after the builds on which the game crashed and hung more often.
    FaultyNvidiaDriver {
        found: String,
        wanted: &'static str,
    },
    /// NVIDIA's own shader cache in `folder` holds `size` bytes, more than its index covers.
    FullNvidiaShaderCache {
        folder: PathBuf,
        size: u64,
    },
    /// HDR is on for an NVIDIA card, where nobody has tried it.
    HdrOnNvidia,

    /// Microsoft's Visual C++ 2015-2022 runtime files that `larp.exe` loads, missing both beside it
    /// and in Windows' own folder.
    NoVisualCppRuntime {
        missing: Vec<&'static str>,
    },
    /// The larp folder that Play starts lacks this part of larp's package, as a path below it.
    IncompleteLarp {
        missing: &'static str,
    },
    /// Windows could not answer what larp asks of the card, so whether it lacks anything is not
    /// known: larp asks again when it starts.
    CapabilitiesUnknown {
        card: String,
    },
    /// The processor lacks a feature the chosen build needs.
    ProcessorLacks {
        missing: Vec<CpuFeature>,
    },
    /// The card's driver is from before 2025: AMD and NVIDIA drivers from before 2025 report a
    /// first number below 32.
    DriverBefore2025 {
        maker: Maker,
        found: String,
    },
    /// Resizable BAR / Smart Access Memory is off on the picked card.
    ReBarOff,
    /// Windows Game Mode is off.
    GameModeOff,
    /// Too little memory can still be committed for the game.
    LowCommitRoom {
        free: u64,
        needed: u64,
    },
    /// NVIDIA's driver gives larp a shader heap of `found` MiB. `larp` is the `larp.exe` whose
    /// `nv-profile --mb <wanted>` raises it, with administrator rights; `None` where larp's
    /// profile is not the one that holds it, which that command would not change.
    SmallShaderHeap {
        found: u32,
        wanted: u32,
        larp: Option<PathBuf>,
    },
    /// Windows' Graphics settings do not set this `larp.exe` to High performance, so Windows may
    /// start it on the card built into the processor.
    NotHighPerformance {
        larp: PathBuf,
    },
    /// Windows keeps no page file.
    PageFileOff,
    /// The page files' sizes add up to at most `maximum` bytes.
    SmallPageFile {
        maximum: u64,
        wanted: u64,
    },
    /// Windows sizes the page file, and its drive has `free` bytes left for it.
    PageFileDriveFull {
        free: u64,
        wanted: u64,
    },
    /// Hardware-accelerated GPU scheduling is off.
    GpuSchedulingOff,
    /// NVIDIA's driver is older than the one that brings DLSS 4 frame generation and fewer driver
    /// resets.
    OldDriverForDlss {
        found: String,
        wanted: &'static str,
    },
}

impl Problem {
    /// Whether the game cannot start with it.
    #[must_use]
    pub fn blocks(&self) -> bool {
        match self {
            Self::NoGraphicsCard
            | Self::NoVulkanLoader { .. }
            | Self::NoGraphicsDriver { .. }
            | Self::GraphicsDriverCrashed { .. }
            | Self::GraphicsDriverHung { .. }
            | Self::GraphicsDriverRefused { .. }
            | Self::CardLacks { .. }
            | Self::TooLittleVideoMemory { .. }
            | Self::TooLittleMemory { .. }
            | Self::NoWaylandSession
            | Self::FlatpakSandbox { .. }
            | Self::MissingProgram { .. }
            | Self::OldProgram { .. }
            | Self::PlainPulseAudio { .. }
            | Self::NamespacesForbidden { .. }
            | Self::TooLittleSpace { .. }
            | Self::NvidiaModesetOff
            | Self::NvidiaDeviceMissing { .. }
            | Self::NvidiaDeviceLocked { .. }
            | Self::NoVisualCppRuntime { .. }
            | Self::IncompleteLarp { .. }
            | Self::ProcessorLacks { .. } => true,
            Self::CardsUnknown { .. }
            | Self::UnusedCard { .. }
            | Self::OldGraphicsDriver(_)
            | Self::PartialRayTracing { .. }
            | Self::LowVideoMemory { .. }
            | Self::LowMemory { .. }
            | Self::LowSpaceForShaders { .. }
            | Self::NoNtsync { .. }
            | Self::NoDesktopPortal { .. }
            | Self::FaultyNvidiaDriver { .. }
            | Self::FullNvidiaShaderCache { .. }
            | Self::HdrOnNvidia
            | Self::CapabilitiesUnknown { .. }
            | Self::DriverBefore2025 { .. }
            | Self::ReBarOff
            | Self::GameModeOff
            | Self::LowCommitRoom { .. }
            | Self::SmallShaderHeap { .. }
            | Self::NotHighPerformance { .. }
            | Self::PageFileOff
            | Self::SmallPageFile { .. }
            | Self::PageFileDriveFull { .. }
            | Self::GpuSchedulingOff
            | Self::OldDriverForDlss { .. } => false,
        }
    }
}

/// Asks the graphics drivers and looks at the system. Blocks for as long as [`cards`] does, so it
/// belongs on a thread other than the window's.
#[cfg(target_os = "linux")]
#[must_use]
pub fn check(computer: &Computer, needs: &Needs) -> Report {
    let facts = system::facts(computer, &needs.data_folder);
    let (cards, trouble) = match cards(&computer.launcher) {
        Ok(cards) => (cards, None),
        Err(error) => (Vec::new(), Some(error)),
    };
    let card = pick(&cards).cloned();
    let mut problems = match trouble {
        Some(error) => vec![asking_failed(error, &facts)],
        None => about_cards(card.as_ref(), &cards, &facts),
    };
    // NVIDIA's own driver alone opens these nodes, and only in the sandbox can it not make them.
    let nvidia = card
        .as_ref()
        .filter(|card| {
            card.driver.id == DriverId::Nvidia
                && needs.sandbox != Sandbox::Off
                && facts.flatpak.is_none()
        })
        .map(|_| system::nvidia_devices(computer));
    problems.extend(about_system(needs, &facts, nvidia));
    if card
        .as_ref()
        .is_some_and(|card| card.maker == Maker::Nvidia)
    {
        problems.extend(about_nvidia(needs));
    }
    // Stable: what blocks stays in its order, and so does the advice.
    problems.sort_by_key(|problem| !problem.blocks());
    // Setup needs the sandbox for the first Windows folder even when it is off for Play.
    if let Some(flatpak) = facts.flatpak {
        problems.insert(
            0,
            Problem::FlatpakSandbox {
                steam: flatpak.steam,
            },
        );
    }
    Report {
        cards,
        card,
        wayland: facts.wayland,
        memory: facts.memory,
        threads: facts.threads,
        display: facts.display,
        system: SystemFacts::default(),
        problems,
    }
}

#[cfg(target_os = "linux")]
fn asking_failed(error: CardsError, facts: &Facts) -> Problem {
    match error {
        CardsError::NoVulkanLoader if facts.card_makers.is_empty() => Problem::NoGraphicsCard,
        CardsError::NoVulkanLoader => Problem::NoVulkanLoader {
            package: facts.package(Thing::VulkanLoader),
        },
        CardsError::Crashed { status } => Problem::GraphicsDriverCrashed { status },
        CardsError::Hung { after } => Problem::GraphicsDriverHung { after },
        CardsError::Refused { reason } => Problem::GraphicsDriverRefused { reason },
        CardsError::Ask(error) => Problem::CardsUnknown {
            reason: error.to_string(),
        },
    }
}

#[cfg(target_os = "linux")]
fn about_cards(picked: Option<&Card>, cards: &[Card], facts: &Facts) -> Vec<Problem> {
    let without_driver = facts
        .card_makers
        .iter()
        .copied()
        .find(|maker| cards.iter().all(|card| card.maker != *maker));
    let Some(card) = picked else {
        return vec![match without_driver {
            None => Problem::NoGraphicsCard,
            Some(maker) => no_driver(maker, facts),
        }];
    };
    if wants_its_makers_driver(card) {
        return vec![no_driver(card.maker, facts)];
    }
    let mut problems = judge(card);
    if let Some(maker) = without_driver.filter(|_| card.kind != Kind::Own) {
        // The card built into the processor is no reason to send the person away while the real one
        // only wants its driver.
        if problems.iter().any(Problem::blocks) {
            return vec![no_driver(maker, facts)];
        }
        let DriverHint {
            installed,
            package,
            headers,
        } = DriverHint::of(maker, facts);
        problems.push(Problem::UnusedCard {
            maker,
            installed,
            package,
            headers,
        });
    }
    problems
}

/// What a card that no driver shows wants.
#[cfg(target_os = "linux")]
struct DriverHint {
    installed: bool,
    package: Option<&'static str>,
    headers: Option<String>,
}

#[cfg(target_os = "linux")]
impl DriverHint {
    fn of(maker: Maker, facts: &Facts) -> Self {
        Self {
            installed: facts.driver_installed(maker),
            package: facts.driver_package(maker),
            headers: facts.headers_package(maker),
        }
    }
}

#[cfg(target_os = "linux")]
fn no_driver(maker: Maker, facts: &Facts) -> Problem {
    let DriverHint {
        installed,
        package,
        headers,
    } = DriverHint::of(maker, facts);
    Problem::NoGraphicsDriver {
        maker,
        installed,
        package,
        headers,
    }
}

/// Mesa's driver for NVIDIA cards has no ray tracing. A card that it shows without barycentrics is
/// older than those that larp runs on, and no driver helps it.
#[cfg(target_os = "linux")]
fn wants_its_makers_driver(card: &Card) -> bool {
    card.maker == Maker::Nvidia
        && card.driver.id != DriverId::Nvidia
        && !card.missing.is_empty()
        && !card.missing.contains(&Feature::Barycentrics)
}

#[cfg(target_os = "linux")]
fn judge(card: &Card) -> Vec<Problem> {
    let mut problems = Vec::new();
    let mut old_driver = old_driver(card);
    if !card.missing.is_empty() {
        problems.push(Problem::CardLacks {
            card: card.name.clone(),
            features: card.missing.clone(),
            old_driver: old_driver.take(),
        });
    }
    problems.extend(too_little_video_memory(card));
    problems.extend(old_driver.map(Problem::OldGraphicsDriver));
    problems.extend(faulty_nvidia_driver(card));
    if card.missing.is_empty() && !card.full_ray_tracing {
        problems.push(Problem::PartialRayTracing {
            card: card.name.clone(),
        });
    }
    problems.extend(low_video_memory(card));
    problems
}

pub(super) fn too_little_video_memory(card: &Card) -> Option<Problem> {
    (card.video_memory < LEAST_VIDEO_MEMORY.counted).then(|| Problem::TooLittleVideoMemory {
        card: card.name.clone(),
        found: card.video_memory,
        needed: LEAST_VIDEO_MEMORY.nominal,
    })
}

pub(super) fn low_video_memory(card: &Card) -> Option<Problem> {
    let range = LEAST_VIDEO_MEMORY.counted..GOOD_VIDEO_MEMORY.counted;
    range
        .contains(&card.video_memory)
        .then(|| Problem::LowVideoMemory {
            card: card.name.clone(),
            found: card.video_memory,
            recommended: GOOD_VIDEO_MEMORY.nominal,
        })
}

/// Too little or little memory (RAM); a size nobody could read sends nobody away.
pub(super) fn about_memory(found: Option<u64>) -> Option<Problem> {
    let found = found?;
    if found < LEAST_MEMORY.counted {
        Some(Problem::TooLittleMemory {
            found,
            needed: LEAST_MEMORY.nominal,
        })
    } else if found < TIGHT_MEMORY.counted {
        Some(Problem::LowMemory {
            found,
            tight: TIGHT_MEMORY.nominal,
        })
    } else {
        None
    }
}

/// Too little space for the download, or too little for the shaders, which on the same drive is
/// what the download leaves.
pub(super) fn about_space(space: &Space, needs: &Needs) -> Option<Problem> {
    let found = space.downloads?;
    let Some(after) = found.checked_sub(needs.to_download) else {
        return Some(Problem::TooLittleSpace {
            folder: space.folder.clone(),
            found,
            needed: needs.to_download,
            missing: needs.to_download.saturating_sub(found),
        });
    };
    let left = space.shaders.unwrap_or(after);
    (left < needs.for_shaders).then_some(Problem::LowSpaceForShaders {
        left,
        needed: needs.for_shaders,
    })
}

#[cfg(target_os = "linux")]
fn old_driver(card: &Card) -> Option<OldDriver> {
    let (oldest, needed) = match card.driver.id {
        DriverId::Radv => OLDEST_RADV,
        DriverId::Nvidia => OLDEST_NVIDIA,
        DriverId::Anv if !card.missing.is_empty() => FIRST_ABLE_ANV,
        DriverId::Anv | DriverId::Other => return None,
    };
    (card.driver.number < oldest).then(|| OldDriver {
        found: card.driver.version.clone(),
        needed,
    })
}

/// A driver below vkd3d-proton's floor is [`old_driver`]'s, and a card that lacks a feature does
/// not start the game on this driver, so the crashes of a running game are no advice for it.
#[cfg(target_os = "linux")]
fn faulty_nvidia_driver(card: &Card) -> Option<Problem> {
    let (advised, wanted) = ADVISED_NVIDIA;
    let faulty = OLDEST_NVIDIA.0..advised;
    let applies = card.driver.id == DriverId::Nvidia && card.missing.is_empty();
    (applies && faulty.contains(&card.driver.number)).then(|| Problem::FaultyNvidiaDriver {
        found: card.driver.version.clone(),
        wanted,
    })
}

/// Advice for an NVIDIA card whatever its driver: what the start sets for NVIDIA's own shader cache
/// and for HDR.
#[cfg(target_os = "linux")]
fn about_nvidia(needs: &Needs) -> Vec<Problem> {
    let folder = needs.nvidia_shader_cache.clone();
    let size = system::size_of(&folder);
    let mut problems = Vec::new();
    if size > NVIDIA_CACHE_INDEXED {
        problems.push(Problem::FullNvidiaShaderCache { folder, size });
    }
    if needs.hdr {
        problems.push(Problem::HdrOnNvidia);
    }
    problems
}

#[cfg(target_os = "linux")]
fn about_system(needs: &Needs, facts: &Facts, nvidia: Option<NvidiaDevices>) -> Vec<Problem> {
    let mut problems: Vec<Problem> = about_memory(facts.memory).into_iter().collect();
    // Inside Flatpak what the sandbox needs cannot help: its own problem stands for all of it.
    if needs.sandbox != Sandbox::Off && facts.flatpak.is_none() {
        problems.extend(about_sandbox(&needs.sandbox, facts, nvidia));
    }
    problems.extend(match &facts.python {
        Installed::Absent => Some(Problem::MissingProgram {
            program: PYTHON,
            package: facts.package(Thing::Program(PYTHON)),
        }),
        Installed::There(version) => too_old(PYTHON, version.as_ref(), OLDEST_PYTHON, facts),
    });
    problems.extend(about_space(&facts.space, needs));
    if !facts.ntsync {
        problems.push(Problem::NoNtsync {
            old_kernel: facts.old_kernel,
        });
    }
    if !facts.portal {
        problems.push(Problem::NoDesktopPortal {
            package: facts.package(Thing::Portal),
        });
    }
    problems
}

/// What only the sandbox needs. `nvidia` is there when the game runs on NVIDIA's own driver.
#[cfg(target_os = "linux")]
fn about_sandbox(sandbox: &Sandbox, facts: &Facts, nvidia: Option<NvidiaDevices>) -> Vec<Problem> {
    let mut problems = Vec::new();
    if facts.wayland.is_none() {
        problems.push(Problem::NoWaylandSession);
    }
    match sandbox {
        Sandbox::BubblewrapMissing => problems.push(Problem::MissingProgram {
            program: "bwrap",
            package: facts.package(Thing::Program("bwrap")),
        }),
        Sandbox::NamespacesForbidden { message } => problems.push(Problem::NamespacesForbidden {
            message: message.clone(),
            rule: facts.namespace_rule,
        }),
        Sandbox::Off | Sandbox::Works | Sandbox::Untried => {}
    }
    if let Some(nvidia) = nvidia {
        if !nvidia.modeset {
            problems.push(Problem::NvidiaModesetOff);
        }
        problems.extend(
            nvidia
                .missing
                .into_iter()
                .map(|node| Problem::NvidiaDeviceMissing { node }),
        );
        problems.extend(
            nvidia
                .locked
                .into_iter()
                .map(|node| Problem::NvidiaDeviceLocked { node }),
        );
    }
    // Before PulseAudio: installing pipewire-pulse cannot help a PipeWire too old for the sandbox.
    if let Installed::There(version) = &facts.pipewire {
        problems.extend(too_old(PIPEWIRE, version.as_ref(), OLDEST_PIPEWIRE, facts));
    }
    // Where the two cannot be installed side by side, the one fix is to replace PulseAudio.
    let plain_pulseaudio = facts.pulseaudio && !facts.programs.contains(&PIPEWIRE_PULSE);
    if plain_pulseaudio {
        problems.push(Problem::PlainPulseAudio {
            package: facts.package(Thing::Program(PIPEWIRE_PULSE)),
        });
    }
    let absent = SOUND_PROGRAMS.into_iter().filter(|program| {
        !facts.programs.contains(program) && !(plain_pulseaudio && *program == PIPEWIRE_PULSE)
    });
    problems.extend(absent.map(|program| Problem::MissingProgram {
        program,
        package: facts.package(Thing::Program(program)),
    }));
    problems
}

/// A version that cannot be read sends nobody away: the start names what fails.
#[cfg(target_os = "linux")]
fn too_old(
    program: &'static str,
    version: Option<&Version>,
    (oldest, needed): ([u32; 3], &'static str),
    facts: &Facts,
) -> Option<Problem> {
    let version = version.filter(|version| version.number < oldest)?;
    Some(Problem::OldProgram {
        program,
        found: version.text.clone(),
        needed,
        package: facts.package(Thing::Program(program)),
    })
}
