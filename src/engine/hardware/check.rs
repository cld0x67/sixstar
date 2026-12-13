//! What stops the game from starting on this computer, and what makes it run worse than it could.

use std::path::PathBuf;
use std::time::Duration;

use super::cards::{Card, CardsError, DriverId, Feature, Kind, Maker, cards, pick};
use super::system::{self, Computer, Facts, Thing};

const GIB: u64 = 1 << 30;

/// What the sandbox runs to give the game a sound system. Playing it on the desktop needs no
/// program.
pub const SOUND_PROGRAMS: [&str; 5] = [
    "pipewire",
    "wireplumber",
    "pipewire-pulse",
    "pactl",
    "pacat",
];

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

/// What vkd3d-proton, which draws the game under Proton, asks of each driver.
const OLDEST_RADV: ([u32; 3], &str) = ([26, 1, 0], "Mesa 26.1");
const OLDEST_NVIDIA: ([u32; 3], &str) = ([595, 0, 0], "595");
/// vkd3d-proton names no version for Intel. This is the first one with every feature larp needs on
/// the cards that have them.
const FIRST_ABLE_ANV: ([u32; 3], &str) = ([25, 2, 0], "Mesa 25.2");

/// An amount the way it is written on the box, and the least a computer of that size reports.
struct Amount {
    nominal: u64,
    counted: u64,
}

/// What this start of the game asks of the computer.
#[derive(Debug, Clone)]
pub struct Needs {
    pub sandbox: Sandbox,
    /// The launcher's data folder; it does not have to exist yet.
    pub data_folder: PathBuf,
    /// Bytes still to be downloaded and unpacked there.
    pub to_download: u64,
    /// Bytes the game's shaders will still take there: [`SHADER_SPACE`] before the first start.
    pub for_shaders: u64,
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

#[derive(Debug, Clone)]
pub struct Report {
    /// Every device the drivers know, software included.
    pub cards: Vec<Card>,
    /// The one the game will run on.
    pub card: Option<Card>,
    /// The socket of the person's Wayland session.
    pub wayland: Option<PathBuf>,
    /// What has to be fixed first comes first, and everything that blocks comes before advice.
    pub problems: Vec<Problem>,
}

/// A driver too old for larp. Both are versions in the words of the driver's maker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OldDriver {
    pub found: String,
    pub needed: &'static str,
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
    MissingProgram {
        program: &'static str,
        package: Option<&'static str>,
    },
    NamespacesForbidden {
        message: String,
    },
    /// Too little for what is still to be downloaded.
    TooLittleSpace {
        found: u64,
        needed: u64,
        missing: u64,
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
            | Self::MissingProgram { .. }
            | Self::NamespacesForbidden { .. }
            | Self::TooLittleSpace { .. } => true,
            Self::CardsUnknown { .. }
            | Self::UnusedCard { .. }
            | Self::OldGraphicsDriver(_)
            | Self::PartialRayTracing { .. }
            | Self::LowVideoMemory { .. }
            | Self::LowMemory { .. }
            | Self::LowSpaceForShaders { .. }
            | Self::NoNtsync { .. }
            | Self::NoDesktopPortal { .. } => false,
        }
    }
}

/// Asks the graphics drivers and looks at the system. Blocks for as long as [`cards`] does, so it
/// belongs on a thread other than the window's.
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
    problems.extend(about_system(needs, &facts));
    // Stable: what blocks stays in its order, and so does the advice.
    problems.sort_by_key(|problem| !problem.blocks());
    Report {
        cards,
        card,
        wayland: facts.wayland,
        problems,
    }
}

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

fn about_cards(picked: Option<&Card>, cards: &[Card], facts: &Facts) -> Vec<Problem> {
    let without_driver = facts
        .card_makers
        .iter()
        .copied()
        .find(|maker| cards.iter().all(|card| card.maker != *maker));
    let Some(card) = picked else {
        return vec![match without_driver {
            None => Problem::NoGraphicsCard,
            Some(maker) => Problem::NoGraphicsDriver {
                maker,
                installed: facts.drivers.contains(&maker),
                package: facts.driver_package(maker),
            },
        }];
    };
    if wants_its_makers_driver(card) {
        return vec![Problem::NoGraphicsDriver {
            maker: card.maker,
            installed: facts.drivers.contains(&card.maker),
            package: facts.driver_package(card.maker),
        }];
    }
    let mut problems = judge(card);
    if let Some(maker) = without_driver.filter(|_| card.kind != Kind::Own) {
        let installed = facts.drivers.contains(&maker);
        let package = facts.driver_package(maker);
        // The card built into the processor is no reason to send the person away while the real one
        // only wants its driver.
        if problems.iter().any(Problem::blocks) {
            return vec![Problem::NoGraphicsDriver {
                maker,
                installed,
                package,
            }];
        }
        problems.push(Problem::UnusedCard {
            maker,
            installed,
            package,
        });
    }
    problems
}

/// Mesa's driver for NVIDIA cards has no ray tracing. A card that it shows without barycentrics is
/// older than those that larp runs on, and no driver helps it.
fn wants_its_makers_driver(card: &Card) -> bool {
    card.maker == Maker::Nvidia
        && card.driver.id != DriverId::Nvidia
        && !card.missing.is_empty()
        && !card.missing.contains(&Feature::Barycentrics)
}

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
    let found = card.video_memory;
    if found < LEAST_VIDEO_MEMORY.counted {
        problems.push(Problem::TooLittleVideoMemory {
            card: card.name.clone(),
            found,
            needed: LEAST_VIDEO_MEMORY.nominal,
        });
    }
    problems.extend(old_driver.map(Problem::OldGraphicsDriver));
    if card.missing.is_empty() && !card.full_ray_tracing {
        problems.push(Problem::PartialRayTracing {
            card: card.name.clone(),
        });
    }
    if (LEAST_VIDEO_MEMORY.counted..GOOD_VIDEO_MEMORY.counted).contains(&found) {
        problems.push(Problem::LowVideoMemory {
            card: card.name.clone(),
            found,
            recommended: GOOD_VIDEO_MEMORY.nominal,
        });
    }
    problems
}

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

fn about_system(needs: &Needs, facts: &Facts) -> Vec<Problem> {
    let mut problems = Vec::new();
    if let Some(found) = facts.memory {
        if found < LEAST_MEMORY.counted {
            problems.push(Problem::TooLittleMemory {
                found,
                needed: LEAST_MEMORY.nominal,
            });
        } else if found < TIGHT_MEMORY.counted {
            problems.push(Problem::LowMemory {
                found,
                tight: TIGHT_MEMORY.nominal,
            });
        }
    }
    if needs.sandbox != Sandbox::Off {
        problems.extend(about_sandbox(&needs.sandbox, facts));
    }
    if let Some(found) = facts.space {
        let left = found.checked_sub(needs.to_download);
        match left {
            None => problems.push(Problem::TooLittleSpace {
                found,
                needed: needs.to_download,
                missing: needs.to_download - found,
            }),
            Some(left) if left < needs.for_shaders => problems.push(Problem::LowSpaceForShaders {
                left,
                needed: needs.for_shaders,
            }),
            Some(_) => {}
        }
    }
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

/// What only the sandbox needs.
fn about_sandbox(sandbox: &Sandbox, facts: &Facts) -> Vec<Problem> {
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
        }),
        Sandbox::Off | Sandbox::Works | Sandbox::Untried => {}
    }
    let absent = SOUND_PROGRAMS
        .into_iter()
        .filter(|program| !facts.programs.contains(program));
    problems.extend(absent.map(|program| Problem::MissingProgram {
        program,
        package: facts.package(Thing::Program(program)),
    }));
    problems
}
