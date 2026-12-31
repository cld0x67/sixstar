//! What larp's lines say: its own lines are read from its source, their meanings from its
//! `docs/troubleshooting-and-crashes.md`, and the exit code line from the batch file that its
//! `linux/run.sh` starts the game with.

use super::{Crash, Ended, Shaders, Verdict};

/// What larp documents for an exit code or a line it ended with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Known {
    DeviceRemoved,
    DeviceHung,
    AccessViolation,
    Abort,
    /// The card has no DirectX ray tracing.
    NoRayTracing,
    /// The card lacks another feature larp needs.
    UnsupportedCard,
    /// An assertion in the game.
    Breakpoint,
    /// The processor lacks instructions the build needs.
    MissingInstructions,
    /// No copy of a texture that the processor has to read.
    NoHostCopy,
    /// larp made no Direct3D 12 device.
    NoDevice,
    /// larp's own shaders are not beside it.
    NoReplacementShaders,
    /// The game ended before it began its first frame.
    NoFirstFrame,
    EmptyReplacementShaders,
    NotResponding,
}

impl Known {
    /// The meaning in larp's own words.
    #[must_use]
    pub fn larp_words(self) -> &'static str {
        match self {
            Self::DeviceRemoved => "DXGI_ERROR_DEVICE_REMOVED (GPU hung / driver reset)",
            Self::DeviceHung => "DXGI_ERROR_DEVICE_HUNG",
            Self::AccessViolation => "Access violation",
            Self::Abort => "Abort",
            Self::NoRayTracing => "larp's own stop: the GPU has no DirectX ray tracing",
            Self::UnsupportedCard => {
                "Cards without DXR / SM 6.6 are not supported by Larp's GPU layer"
            }
            Self::Breakpoint => "Engine breakpoint / assertion (int3)",
            Self::MissingInstructions => {
                "larp's own stop: this build uses instructions the processor doesn't have"
            }
            Self::NoHostCopy => "the CPU readback path has no usable host copy",
            Self::NoDevice => "host-device initialization failure",
            Self::NoReplacementShaders => "larp.exe ran outside the Larp runtime folder",
            Self::NoFirstFrame => "larp ended before its first frame",
            Self::EmptyReplacementShaders => "the replacement shader folder is empty",
            Self::NotResponding => "Windows ended larp.exe after it stopped responding",
        }
    }

    fn of_code(code: i32) -> Option<Self> {
        Some(match code {
            -2_005_270_523 => Self::DeviceRemoved,
            -2_005_270_522 => Self::DeviceHung,
            -1_073_741_819 => Self::AccessViolation,
            -1_073_740_791 => Self::Abort,
            78 => Self::NoRayTracing,
            1_313_817_424 => Self::MissingInstructions,
            -2_147_483_645 => Self::Breakpoint,
            -805_306_369 => Self::NotResponding,
            _ => return None,
        })
    }
}

/// Lines that larp, the game or Wine end a run with, by what they mean. The first that a line
/// holds counts.
const FATAL: [(&str, Option<Known>); 12] = [
    (
        "host device: unsupported GPU: it reports no DirectX ray tracing",
        Some(Known::NoRayTracing),
    ),
    ("host device: unsupported GPU", Some(Known::UnsupportedCard)),
    (
        "host device: no D3D12 device; command lists will not run",
        Some(Known::NoDevice),
    ),
    (
        "host device: no usable D3D12 device (",
        Some(Known::NoDevice),
    ),
    (
        "host device: the D3D12 device was made, but ",
        Some(Known::NoDevice),
    ),
    (
        "(WaterTarget): no host copy of the texture; stopping",
        Some(Known::NoHostCopy),
    ),
    (
        "no replacement shaders: none of these folders exists",
        Some(Known::NoReplacementShaders),
    ),
    (
        "no replacement shaders: this folder holds none of them",
        Some(Known::EmptyReplacementShaders),
    ),
    ("; device removed: ", Some(Known::DeviceRemoved)),
    ("larp: unhandled exception", None),
    ("larp: panic on thread", None),
    ("wine: Unhandled", None),
];
/// The reason of a removed device that means it hung rather than went away.
const HUNG: &str = "887a0006";

const QUEUED: &str = "pipelines: those of the title's creations in earlier runs are queued";
const ALL_MADE: &str = "pipelines: every queued one is made, the title gets its input";
/// larp v1.4.0, when the title got its input before the last pipeline was made.
const WARMUP_DONE: &str = "pipelines: every queued one is made, startup warmup complete";
/// The title's render phases are built and the hold ends; v1.4.0 writes the first line, v1.4.1 and
/// later the second.
const PHASES_BUILT: [&str; 2] = [
    "pipelines: the title's render phases are built, it was held until every queued pipeline was made",
    "pipelines: the title's render phases are built, it was held for the queued pipelines",
];
/// larp lets the title start while pipelines stay queued; v1.4.1 and v1.4.2 write these two lines.
const LET_GO: [&str; 2] = [
    "pipelines: the rest would take hours, the world starts now and they are made in play, those it asks for first",
    "pipelines: preparation will continue in play. First uses may hitch.",
];
/// Another maker's build writes this every 10 s while pipelines are queued or made.
const PROGRESS: &str = "pipeline progress: queue and pipeline cache activity";
const BEING_MADE: &str = " being made)";
const PRESENTING: &str = "swap chain: presenting to a window";
/// After the hold, larp shows its progress only for a batch of this many or more; fewer are made
/// beside the pictures while the person plays (`SHOWN_FROM` in larp's `pipeline/make.rs`).
const SHOWN_FROM: u64 = 10;
const FIRST_FRAME_STALL: (&str, &str) = ("stall: no frame begun for ", " s (frame 1)");
const EXIT: (&str, &str) = ("[larp exited with code ", "]");

/// Whether the title is held, has its input, or was let go while pipelines stayed queued.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Play {
    #[default]
    Held,
    Playing,
    Released,
}

/// What larp has said so far. The log is the game's own output, so a line the game writes may
/// change only what the window says of the wait, never how the run ends.
#[derive(Debug, Default)]
pub(super) struct Said {
    pictures: bool,
    /// Shaders queued or being made, and how many in all when a total is named.
    left: u64,
    all: Option<u64>,
    play: Play,
    /// The batch under way reached [`SHOWN_FROM`].
    shown: bool,
    fatal: Option<Fatal>,
    first_frame_stall: Option<String>,
    code: Option<i32>,
}

impl Said {
    pub(super) fn line(&mut self, line: &str) {
        if let Some(code) = exit_code(line) {
            self.code = Some(code);
        } else if line.contains(QUEUED) {
            if let Some(queued) = field(line, "queued") {
                self.batch(queued, Some(queued));
            }
        } else if line.contains(ALL_MADE)
            || line.contains(WARMUP_DONE)
            || PHASES_BUILT.iter().any(|built| line.contains(*built))
        {
            if self.play == Play::Held {
                self.play = Play::Playing;
            }
            self.batch(0, None);
        } else if LET_GO.iter().any(|let_go| line.contains(*let_go)) {
            self.play = Play::Released;
            self.batch(0, None);
        } else if line.contains(PROGRESS) {
            // After the title has its input the game plays, and a wrong preparing line there is
            // worse than none.
            if self.play == Play::Held
                && let Some(waiting) = field(line, "waiting")
            {
                let all = field(line, "made").map(|made| made.saturating_add(waiting));
                self.batch(waiting, all);
            }
        } else if let Some(left) = being_made(line) {
            self.note_being_made(left);
        } else if line.contains(PRESENTING) {
            self.pictures = true;
        }
        self.note_failure(line);
    }

    /// Notes a failure line larp documents, whatever wait phrase else the line carries.
    fn note_failure(&mut self, line: &str) {
        if self.first_frame_stall.is_none() && first_frame_stall(line) {
            self.first_frame_stall = Some(line.to_owned());
        } else if self.fatal.is_none() {
            self.fatal = Fatal::of(line);
        }
    }

    /// One `(<count> being made)` reading: a named total grows by what the title queued since
    /// the last reading, so what was made stays; with no total named, the first rise of a shown
    /// wait names one, the new count, with nothing made yet.
    fn note_being_made(&mut self, left: u64) {
        let showing = self.play == Play::Held || self.shown;
        let all = match self.all {
            Some(all) => Some(all.saturating_add(left.saturating_sub(self.left))),
            None if showing && self.left > 0 && left > self.left => Some(left),
            None => None,
        };
        self.batch(left, all);
    }

    fn batch(&mut self, left: u64, all: Option<u64>) {
        self.left = left;
        self.all = all.filter(|_| left > 0);
        self.shown = left > 0 && (self.shown || left >= SHOWN_FROM);
    }

    pub(super) fn shaders(&self) -> Option<Shaders> {
        let waiting =
            self.left > 0 && self.play != Play::Released && (self.play == Play::Held || self.shown);
        waiting.then_some(Shaders {
            left: self.left,
            all: self.all,
        })
    }

    pub(super) fn pictures(&self) -> bool {
        self.pictures
    }

    pub(super) fn verdict(&self, ended: Ended) -> Verdict {
        let Ended::ByItself { code: process_code } = ended else {
            return Verdict::Stopped;
        };
        // umu passes no code of a Windows program on, so larp's own line wins.
        let code = self.code.or(process_code);
        let fatal = self.fatal.clone().or_else(|| {
            let line = self.first_frame_stall.clone().filter(|_| !self.pictures)?;
            Some(Fatal {
                line,
                known: Some(Known::NoFirstFrame),
            })
        });
        match fatal {
            None if code == Some(0) => Verdict::Ended,
            None => Verdict::Crashed(Crash {
                code,
                line: None,
                known: code.and_then(Known::of_code),
            }),
            Some(Fatal { line, known }) => Verdict::Crashed(Crash {
                code,
                line: Some(line),
                known: known.or_else(|| code.and_then(Known::of_code)),
            }),
        }
    }
}

/// The code in the line the batch file writes after larp: `[larp exited with code <code>]`.
fn exit_code(line: &str) -> Option<i32> {
    let (start, end) = EXIT;
    let (code, _) = line.strip_prefix(start)?.split_once(end)?;
    code.parse().ok()
}

/// The number of `name=<number>` among a `tracing` line's fields.
fn field(line: &str, name: &str) -> Option<u64> {
    let (_, rest) = line.split_once(&format!(" {name}="))?;
    let end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

/// The count in `(<count> being made)`, which the line larp writes every 5 s of pictures holds.
fn being_made(line: &str) -> Option<u64> {
    let (before, _) = line.split_once(BEING_MADE)?;
    let (_, count) = before.rsplit_once('(')?;
    count.parse().ok()
}

fn first_frame_stall(line: &str) -> bool {
    let (start, end) = FIRST_FRAME_STALL;
    line.split_once(start)
        .and_then(|(_, rest)| rest.split_once(end))
        .is_some_and(|(seconds, _)| {
            !seconds.is_empty() && seconds.bytes().all(|byte| byte.is_ascii_digit())
        })
}

/// A line that ends a run, with what it means when larp documents that.
#[derive(Debug, Clone)]
struct Fatal {
    line: String,
    known: Option<Known>,
}

impl Fatal {
    fn of(line: &str) -> Option<Self> {
        let &(_, mut known) = FATAL.iter().find(|(text, _)| line.contains(text))?;
        if known == Some(Known::DeviceRemoved) && line.to_ascii_lowercase().contains(HUNG) {
            known = Some(Known::DeviceHung);
        }
        Some(Self {
            line: line.to_owned(),
            known,
        })
    }
}
