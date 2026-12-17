//! The closed table of settings: what a preset, a fix or a person may set, and to which values.
//!
//! A name is on the table only when no value it takes names a path, a library, a program or a
//! file, when the sandbox does not depend on it, and when no value of it is known to take a
//! computer down. `LARP_DLSS_PATH` and `WINEDLLOVERRIDES` load a file, `PROTON_ENABLE_WAYLAND`
//! follows from the sandbox switch, `LARP_WINE_NO_SPARSE` ended a run on an AMD card in a page
//! fault of the card with `1` (measured 2026-12-12) and takes an NVIDIA PC down with `0` (larp's
//! own source), and `LARP_KEEP_GRAPHICS_PIPELINES` is for 64 GB of RAM and more (larp's docs) where
//! the presets are made for 16 GB: none of them is here.

use super::content::{Fault, excerpt};

/// One setting with a value the table allows. There is no other way to make one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Setting {
    allowed: &'static Allowed,
    value: String,
}

impl Setting {
    pub fn new(name: &str, value: &str) -> Result<Self, Fault> {
        let allowed = ALLOWED
            .iter()
            .find(|allowed| allowed.name == name)
            .ok_or_else(|| Fault::UnknownSetting(excerpt(name)))?;
        if !allowed.values.take(value) {
            return Err(Fault::Value {
                name: allowed.name,
                value: excerpt(value),
            });
        }
        Ok(Self {
            allowed,
            value: value.to_owned(),
        })
    }

    pub fn name(&self) -> &'static str {
        self.allowed.name
    }

    pub fn value(&self) -> &str {
        &self.value
    }

    /// The row of the table this setting stands on.
    pub fn allowed(&self) -> &'static Allowed {
        self.allowed
    }

    /// Whether the Proton page's switches decide this setting's name.
    pub(crate) fn switch_decided(&self) -> bool {
        SWITCH_DECIDED.contains(&self.name())
    }
}

/// One row of the table.
#[derive(Debug, PartialEq, Eq)]
pub struct Allowed {
    pub name: &'static str,
    pub place: Place,
    pub values: Values,
    /// Why no value of it can hurt the person's computer or files.
    pub harmless: &'static str,
}

/// Where a setting goes when larp is started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// An environment variable.
    Variable,
    /// A command line option of larp, its value in the argument after it.
    Argument,
}

/// The values a setting takes, spelled exactly like this.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Values {
    OneOf(&'static [&'static str]),
    /// A whole number without sign or leading zeros, both ends included.
    Whole {
        least: u32,
        most: u32,
    },
    /// One or more ASCII letters, digits or `._+-=,`, never holding `..` or a path separator, and
    /// never `help`, on which every Wine program prints Wine's usage and ends at once (measured
    /// 2026-12-16).
    Pathless,
}

impl Values {
    fn take(self, value: &str) -> bool {
        match self {
            Self::OneOf(values) => values.contains(&value),
            // The way back refuses `+5` and `05`, which `parse` takes.
            Self::Whole { least, most } => value.parse().is_ok_and(|number: u32| {
                (least..=most).contains(&number) && number.to_string() == value
            }),
            Self::Pathless => {
                !value.is_empty()
                    && value != "help"
                    && !value.contains("..")
                    && value
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"._+-=,".contains(&byte))
            }
        }
    }
}

const SWITCH: Values = Values::OneOf(&["0", "1"]);
const VKD3D_LEVELS: Values = Values::OneOf(&["none", "err", "info", "fixme", "warn", "trace"]);
const PICTURE: &str = "changes how the picture is drawn and nothing else";
const FRAMES: &str = "changes how frames are timed or generated and nothing else";
const MEMORY: &str = "a number that caps memory the game uses";
const SHADERS: &str = "changes when shaders are compiled or kept in memory, never where";
const DRIVER: &str = "switches one way the graphics driver or larp copies and lays out memory";
const WINDOW: &str = "changes how the game's own window takes the mouse or draws its frame";

/// The names the Proton page's switches decide: the start takes their values from the switches
/// alone, never from a preset, a fix or a single change.
const SWITCH_DECIDED: [&str; 7] = [
    "PROTON_NO_NTSYNC",
    "PROTON_ENABLE_HDR",
    "DXVK_HDR",
    "LARP_HDR",
    "PROTON_FORCE_HDR",
    "PROTON_NO_WM_DECORATION",
    "WAYLANDDRV_RAWINPUT",
];

pub static ALLOWED: &[Allowed] = &[
    argument(
        "--console",
        Values::OneOf(&["series-s", "series-x"]),
        PICTURE,
    ),
    argument("--stream-budget", BUDGET, MEMORY),
    argument("--card-budget", BUDGET, MEMORY),
    variable(
        "LARP_RESOLUTION",
        Values::OneOf(&[
            "1280x720",
            "1664x936",
            "1920x1080",
            "2560x1440",
            "3440x1440",
            "3840x2160",
            "5120x1440",
        ]),
        PICTURE,
    ),
    variable(
        "LARP_UPSCALER",
        // `dittosr` is missing: it loads a library the launcher does not download.
        Values::OneOf(&["off", "dlss", "fsr"]),
        "picks between the upscalers larp ships, and names none of their files",
    ),
    variable(
        "LARP_UPSCALER_SCALE",
        Values::OneOf(&[
            "native",
            "ultra quality",
            "quality",
            "balanced",
            "performance",
            "ultra performance",
        ]),
        PICTURE,
    ),
    variable(
        "LARP_SHARPENING",
        Values::OneOf(&[
            "off", "0.1", "0.2", "0.3", "0.4", "0.5", "0.6", "0.7", "0.8", "0.9", "1",
        ]),
        PICTURE,
    ),
    variable(
        "LARP_TEXTURE_DETAIL",
        Values::OneOf(&["full", "1 level down", "2 levels down"]),
        PICTURE,
    ),
    variable(
        "LARP_DLSS_PRESET",
        // NVIDIA's header marks the other letters as removed or deprecated.
        Values::OneOf(&["J", "K", "L", "M"]),
        PICTURE,
    ),
    variable(
        "LARP_FRAME_GENERATION",
        Values::OneOf(&["off", "2x", "3x", "4x", "5x", "6x"]),
        FRAMES,
    ),
    variable(
        "LARP_FRAME_GENERATOR",
        // `ditto` is missing for the same reason as `dittosr`.
        Values::OneOf(&["dlss", "fsr", "mvfg"]),
        "picks between the generators larp ships, and names none of their files",
    ),
    variable(
        "LARP_FRAME_RATE",
        Values::Whole {
            least: 1,
            most: 1000,
        },
        FRAMES,
    ),
    variable(
        "LARP_REFLEX",
        Values::OneOf(&["off", "on", "boost"]),
        FRAMES,
    ),
    variable(
        "LARP_DISPLAY_MODE",
        Values::OneOf(&["windowed", "borderless"]),
        PICTURE,
    ),
    variable("LARP_HDR", SWITCH, PICTURE),
    variable(
        "LARP_HDR_MAX_NITS",
        Values::Whole {
            least: 200,
            most: 10_000,
        },
        PICTURE,
    ),
    variable(
        "LARP_HDR_PAPER_WHITE",
        Values::Whole {
            least: 80,
            most: 500,
        },
        PICTURE,
    ),
    variable(
        "LARP_PRELOAD_THREADS",
        // larp caps its own count at 4 on 16 GB of RAM; a count set here is not capped, and each
        // worker takes about 0.5 GB.
        Values::Whole { least: 1, most: 4 },
        SHADERS,
    ),
    variable("LARP_KEEP_DRAWN_PIPELINES", SWITCH, SHADERS),
    variable("LARP_KEEP_WORLD_LOAD", SWITCH, SHADERS),
    variable(
        "LARP_PIPELINE_WAIT_MS",
        // larp takes any number; a wait longer than this would only be a frozen picture.
        Values::Whole {
            least: 0,
            most: 100,
        },
        SHADERS,
    ),
    variable(
        "LARP_PIPELINE_BLOBS",
        SWITCH,
        "switches larp's own shader cache on or off, never where it lies",
    ),
    variable(
        "LARP_KEPT_MIPS_MB",
        Values::Whole {
            least: 0,
            most: 4096,
        },
        MEMORY,
    ),
    variable("LARP_AMD_GLASS_PREPASS", SWITCH, PICTURE),
    variable(
        "LARP_GUARD_HOT",
        Values::Whole {
            least: 0,
            most: 10_000,
        },
        DRIVER,
    ),
    variable(
        "LARP_WAIT_SPIN_US",
        Values::Whole {
            least: 0,
            most: 200,
        },
        FRAMES,
    ),
    variable(
        "LARP_TITLE_WATCHDOG",
        Values::OneOf(&["0"]),
        "keeps the game from ending itself while it stands still; Stop still ends it",
    ),
    variable("RADV_DEBUG", Values::OneOf(&["bvh4"]), DRIVER),
    variable(
        "RADV_EXPERIMENTAL",
        Values::OneOf(&["transfer_queue"]),
        DRIVER,
    ),
    variable(
        "radv_disable_dcc_stores",
        Values::OneOf(&["false", "true"]),
        DRIVER,
    ),
    variable("PROTON_NO_NTSYNC", SWITCH, FRAMES),
    variable("PROTON_ENABLE_HDR", SWITCH, PICTURE),
    variable("PROTON_FORCE_HDR", SWITCH, PICTURE),
    variable("PROTON_NO_WM_DECORATION", SWITCH, WINDOW),
    variable("WAYLANDDRV_RAWINPUT", SWITCH, WINDOW),
    variable(
        "PROTON_LOG",
        Values::Pathless,
        "writes Proton's debug log to $HOME, the game's own folder in the sandbox, and changes \
         nothing else",
    ),
    variable(
        "PROTON_FSR4_INDICATOR",
        SWITCH,
        "draws FSR's upscaling and frame-generation watermarks over the picture and changes \
         nothing else",
    ),
    variable(
        "PROTON_DLSS_INDICATOR",
        SWITCH,
        "draws the DLSS indicator over the picture through DXVK-NVAPI and changes nothing else",
    ),
    variable(
        "DXVK_HUD",
        Values::Pathless,
        "draws DXVK's frame rate and stat counters over the picture and writes nothing",
    ),
    variable(
        "DXVK_LOG_LEVEL",
        Values::OneOf(&["none", "error", "warn", "info", "debug"]),
        "sets how much DXVK writes to the run log and changes nothing else",
    ),
    variable(
        "DXVK_DEBUG",
        Values::OneOf(&["capture", "hang", "markers", "validation"]),
        "turns on DXVK's capture, hang, marker or validation debugging and changes nothing else",
    ),
    variable(
        "VKD3D_DEBUG",
        VKD3D_LEVELS,
        "sets how much vkd3d-proton writes to the run log and changes nothing else",
    ),
    variable(
        "VKD3D_SHADER_DEBUG",
        VKD3D_LEVELS,
        "sets how much vkd3d-proton's shader compilers write to the run log and changes nothing \
         else",
    ),
    variable(
        "VKD3D_DISABLE_EXTENSIONS",
        // The one value larp's docs give, against clothes stretched into spikes on NVIDIA's
        // driver; another would hide an extension nobody checked.
        Values::OneOf(&["VK_NV_raw_access_chains"]),
        "hides one Vulkan extension of NVIDIA's from vkd3d-proton, which then draws without it, \
         and changes nothing else",
    ),
    variable(
        "WINEDEBUG",
        Values::Pathless,
        "sets which Wine debug channels write to the run log and changes nothing else",
    ),
];

/// What larp's own parser takes, in MiB.
const BUDGET: Values = Values::Whole {
    least: 1,
    most: 1_048_576,
};

const fn variable(name: &'static str, values: Values, harmless: &'static str) -> Allowed {
    Allowed {
        name,
        place: Place::Variable,
        values,
        harmless,
    }
}

const fn argument(name: &'static str, values: Values, harmless: &'static str) -> Allowed {
    Allowed {
        name,
        place: Place::Argument,
        values,
        harmless,
    }
}
