//! What the window shows and what a person did in it, with nothing about how it is drawn.

use std::collections::BTreeSet;
use std::path::PathBuf;

/// Everything the window shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Screen {
    pub folder: Slot,
    pub exe: Slot,
    pub stage: Stage,
    /// What the sandbox lets the game use.
    pub allowed: BTreeSet<Access>,
    pub picture: Picture,
}

impl Default for Screen {
    /// The first start: nothing chosen yet, sound and controller allowed.
    fn default() -> Self {
        Self {
            folder: Slot::default(),
            exe: Slot::default(),
            stage: Stage::default(),
            allowed: BTreeSet::from([Access::Sound, Access::Controller]),
            picture: Picture::default(),
        }
    }
}

/// The game folder or the game exe.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Slot {
    #[default]
    Empty,
    Filled {
        path: PathBuf,
        origin: Origin,
    },
    /// The other one was chosen and this one could not be found from it.
    NotFound,
}

/// How a path came into its slot. Where it was found is told from the chosen game folder, or from
/// the folder the chosen exe lies in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Chosen,
    FoundInside,
    FoundBeside,
    FoundAbove,
}

/// What the launcher is doing. A missing folder or exe keeps Play disabled in every stage but
/// [`Running`](Self::Running), where the game can always be stopped.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    #[default]
    Ready,
    /// Something besides the two files is missing: one sentence naming it and how to fix it.
    Blocked(String),
    Getting(Vec<Step>),
    Running,
    /// The game ended by itself. Holds the log's lines, of which the last ones are shown.
    Crashed(Vec<String>),
}

/// One thing that is fetched or built before the first start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub name: String,
    pub progress: Progress,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    Waiting,
    /// Bytes; a total of 0 stands for an unknown one.
    Active {
        done: u64,
        total: u64,
    },
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Access {
    Sound,
    Controller,
    Network,
    Microphone,
}

impl Access {
    /// In the order the window lists them.
    pub const ALL: [Self; 4] = [
        Self::Sound,
        Self::Controller,
        Self::Network,
        Self::Microphone,
    ];
}

/// The picture profiles. Without one the window leaves the whole part out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Picture {
    pub profiles: Vec<String>,
    /// Index into `profiles`; one past the end stands for the last.
    pub chosen: usize,
    pub reason: Reason,
}

/// Why the profile was chosen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Reason {
    #[default]
    ChosenByPerson,
    PickedFor {
        card: String,
        memory_gb: u32,
    },
}

/// What a person asked for. The window changes nothing by itself: it shows the next [`Screen`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    ChooseFolder,
    ChooseExe,
    Play,
    Stop,
    CancelGetting,
    Allow(Access, bool),
    /// Index into [`Picture::profiles`].
    PickProfile(usize),
    CopyReport,
    OpenFullLog,
    OpenLogs,
    OpenSettings,
}
