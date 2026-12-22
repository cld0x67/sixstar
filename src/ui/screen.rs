//! What the window shows and what a person did in it, with nothing about how it is drawn.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use super::saves::{SaveAction, SavesPage};

/// Everything the window shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Screen {
    pub folder: Slot,
    pub exe: Slot,
    pub stage: Stage,
    /// What the sandbox lets the game use.
    pub allowed: BTreeSet<Access>,
    pub picture: Picture,
    /// The builds Play can start, on Play's cards, its build sheet and the Builds page.
    pub builds: Builds,
    pub saves: SavesPage,
    pub mods: Mods,
    /// How far the computer is from the first game, which the six stars show.
    pub ready: Readiness,
    /// The place in front; the others keep what they show.
    pub page: Page,
    pub more: More,
    pub logs: Logs,
    /// The window closes: the person asked for it while the game ran, and the game has ended.
    pub close: bool,
    /// The window takes the whole screen: the person asked for that at each start, and this is
    /// the first screen of one.
    pub maximize: bool,
    /// The system the window runs on, which decides its permanent lines and whether the sandbox's
    /// switches and pages are there.
    pub platform: Platform,
    /// The graphics card the game runs on, where its maker's cards are untested on Linux.
    pub untested_card: Option<UntestedCard>,
    /// The button beside the advice in front that fixes it with administrator rights.
    pub elevate: Elevate,
    /// What the panel after a crash says beside the log's lines and offers.
    pub crash: CrashNews,
    /// How the last game ran, in one sentence, until the next one starts.
    pub last_game: Option<String>,
    /// Why the backup after the last game failed, beside how that game ended.
    pub no_backup: Option<String>,
}

impl Default for Screen {
    /// The first start on this system: nothing chosen yet, sound and controller allowed.
    fn default() -> Self {
        Self {
            folder: Slot::default(),
            exe: Slot::default(),
            stage: Stage::default(),
            allowed: BTreeSet::from([Access::Sound, Access::Controller]),
            picture: Picture::default(),
            builds: Builds::default(),
            saves: SavesPage::default(),
            mods: Mods::default(),
            ready: Readiness::default(),
            page: Page::default(),
            more: More::default(),
            logs: Logs::default(),
            close: false,
            maximize: false,
            platform: Platform::THIS,
            untested_card: None,
            elevate: Elevate::default(),
            crash: CrashNews::default(),
            last_game: None,
            no_backup: None,
        }
    }
}

/// What is known of a crash.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CrashNews {
    /// What larp documents for its exit code or its last words.
    pub meaning: Option<String>,
    /// The cause of a known crash, with what the person can do where no button does it.
    pub cause: Option<String>,
    /// The one setting whose change ends the crash, as Settings names it: a button changes it and
    /// starts the game again.
    pub fix: Option<String>,
    /// The report the person asked for, which the window puts on the clipboard once.
    pub report: Option<CopiedReport>,
}

/// A crash's report for the clipboard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CopiedReport {
    /// Counts the copies, so that each is put on the clipboard once.
    pub number: i32,
    pub text: Arc<str>,
}

/// A system the launcher runs on. Only Linux runs the game in a sandbox.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Linux,
    Windows,
    MacOs,
}

impl Platform {
    /// The one this program was built for.
    pub const THIS: Self = if cfg!(windows) {
        Self::Windows
    } else if cfg!(target_os = "macos") {
        Self::MacOs
    } else {
        Self::Linux
    };
}

/// A graphics card nobody played the game with on Linux.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UntestedCard;

/// The button that runs a fix needing administrator rights, as NVIDIA's shader heap on Windows
/// does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Elevate {
    /// No advice in front has such a fix.
    #[default]
    None,
    Offered,
    /// Windows asks for the rights, or the fix runs: pressed once is enough.
    Running,
}

/// The signed offers and the installed packages in the current data folder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub cards: Vec<ModCard>,
    /// Nobody could look into the data folder, so the cards say nothing of what is installed.
    pub unread: bool,
    /// A queued chooser status or failure belongs only to the request that produced it.
    pub request: Option<i32>,
    pub status: Option<String>,
    pub problem: Option<String>,
    pub warning: Option<ModWarning>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModCard {
    pub key: String,
    pub name: String,
    pub line: String,
    pub source: String,
    pub credits: String,
    pub enabled: Option<bool>,
    pub problem: Option<String>,
    pub work: Option<String>,
    pub progress: Option<u8>,
    pub cancel: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModWarning {
    pub request: i32,
    pub name: String,
    pub count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModAction {
    ChooseFile(i32),
    ChooseFolder(i32),
    Discard(i32),
    Confirm(i32),
    Install(String),
    Enable(String, bool),
    Remove(String),
    Cancel(String),
}

/// What the six stars show beside the two slots: the system check, and how much of what the
/// first Play gets is on the computer already.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Readiness {
    /// The system check has answered and found nothing that stops the game.
    pub checked: bool,
    /// The bytes on the computer of every part the first Play gets, one being downloaded counting
    /// the bytes it holds.
    pub have: u64,
    /// The bytes of all those parts; 0 until they are known.
    pub total: u64,
}

/// Which build an action or a question names: larp's official release, which is its own choice,
/// or a build by the id the signed list gives it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BuildRef {
    Official,
    Id(String),
}

/// The builds Play can start: larp's official release first, then the builds from their makers'
/// releases that the signed list offers this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Builds {
    pub cards: Vec<BuildCard>,
    /// The consent token each card showed, in `cards` order: an install or removal runs only
    /// while the build, its source and its install target are those the token was made from.
    pub consents: Vec<String>,
    /// Index into `cards` of the build Play starts; one past the end stands for the last.
    pub chosen: usize,
    /// The build sheet stands over Play's right column.
    pub sheet: bool,
    /// Why nothing can be installed, updated, removed or looked up now; `None` while it can.
    pub unavailable: Option<String>,
    /// The makers' repositories are being asked for their newest releases.
    pub checking: bool,
    /// An install or removal is under way, whether or not a card shows it.
    pub busy: bool,
    /// What an install or removal under way is doing when no card shows it because the build's
    /// source or install target changed since it was asked for.
    pub hidden_work: Option<BuildWork>,
}

impl Default for Builds {
    /// larp's official release alone, chosen, before anything about it is known.
    fn default() -> Self {
        Self {
            cards: vec![BuildCard::official(None, false)],
            consents: vec![String::new()],
            chosen: 0,
            sheet: false,
            unavailable: None,
            checking: false,
            busy: false,
            hidden_work: None,
        }
    }
}

/// One build on its card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildCard {
    /// Which build this is: larp's official release, or the id the signed list gives it.
    pub id: BuildRef,
    /// As the signed list names it; empty for larp's official release, which the window names.
    pub name: String,
    /// The line under the name, as the signed list words it; empty for larp's official release.
    pub line: String,
    pub source: BuildSource,
    /// The version it has, or for larp's official release the one Play gets; `None` while unknown.
    pub version: Option<String>,
    /// That version is on the computer.
    pub installed: bool,
    /// What INSTALL or UPDATE downloads: the newest release its maker's repository offers, where it
    /// differs from the installed one.
    pub offer: Option<BuildOffer>,
    /// Installing or updating it asks first whether to take a build SixStar does not check.
    pub ask_first: bool,
    /// What is being done to it now.
    pub work: Option<BuildWork>,
    /// Why the last look-up, install or removal of it failed.
    pub problem: Option<String>,
}

impl BuildCard {
    /// larp's official release at `version`, on the computer or not.
    #[must_use]
    pub fn official(version: Option<String>, installed: bool) -> Self {
        Self {
            id: BuildRef::Official,
            name: String::new(),
            line: String::new(),
            source: BuildSource::Official,
            version,
            installed,
            offer: None,
            ask_first: false,
            work: None,
            problem: None,
        }
    }

    /// Whether Play can start it once it is chosen: larp's official release, which Play brings
    /// itself, or an installed build the signed list names.
    #[must_use]
    pub fn can_start(&self) -> bool {
        match self.source {
            BuildSource::Official => true,
            BuildSource::Maker => self.installed,
            BuildSource::Unlisted => false,
        }
    }
}

/// Where a build comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuildSource {
    /// larp's official release, which Play itself downloads and checks against the signed list: it
    /// can always be chosen, and asks nothing.
    Official,
    /// Its maker's newest release in the repository the signed list in use names.
    Maker,
    /// The chosen build, which this computer is not offered: it cannot be installed or started, and
    /// shows only while it is the chosen one.
    Unlisted,
}

/// A release that can be installed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildOffer {
    pub version: String,
    /// The download, in bytes.
    pub size: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuildWork {
    /// Its maker's repository is asked for its newest release.
    LookingUp,
    /// Its release is being looked up before its install begins.
    Starting,
    /// Its release is being brought in.
    Installing(Progress),
    Removing,
}

/// A place of the window. Logs stands among the parts of Settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    /// Play.
    #[default]
    Main,
    Builds,
    Mods,
    Saves,
    Settings(Section),
    Logs,
}

/// A part of Settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Graphics,
    Proton,
    Folders,
    Updates,
    Sources,
    Advanced,
    Storage,
    KeyBindings,
    ReleaseNotes,
    AddToSteam,
    InterfaceSize,
    StartMaximized,
}

impl Section {
    /// In the order the window lists them.
    pub const ALL: [Self; 12] = [
        Self::Graphics,
        Self::Proton,
        Self::Folders,
        Self::Updates,
        Self::Sources,
        Self::Advanced,
        Self::Storage,
        Self::KeyBindings,
        Self::ReleaseNotes,
        Self::AddToSteam,
        Self::InterfaceSize,
        Self::StartMaximized,
    ];

    /// Whether it is about the window; every other one is about the game.
    pub(crate) fn is_of_the_window(self) -> bool {
        match self {
            Self::KeyBindings
            | Self::ReleaseNotes
            | Self::AddToSteam
            | Self::InterfaceSize
            | Self::StartMaximized => true,
            Self::Graphics
            | Self::Proton
            | Self::Folders
            | Self::Updates
            | Self::Sources
            | Self::Advanced
            | Self::Storage => false,
        }
    }
}

/// The places whose part of the program is still to come, each with what it waits for. The window
/// leaves out every way to them; a place comes back once it leaves this list.
pub const TO_COME: [(Page, &str); 6] = [
    (
        Page::Settings(Section::Graphics),
        "larp's settings one by one, and presets of the person's own",
    ),
    (
        Page::Settings(Section::Sources),
        "adding download addresses, list hosts and a larp repository",
    ),
    (
        Page::Settings(Section::Storage),
        "counting and clearing what the data folder holds",
    ),
    (
        Page::Settings(Section::KeyBindings),
        "driving the window with keys and pads of the person's choice",
    ),
    (
        Page::Settings(Section::ReleaseNotes),
        "the notes of each version of the launcher",
    ),
    (
        Page::Settings(Section::AddToSteam),
        "adding the launcher to Steam's library",
    ),
];

impl Page {
    /// Whether the window shows a way to it.
    #[must_use]
    pub fn is_here(self) -> bool {
        TO_COME.iter().all(|(page, _)| *page != self)
    }
}

/// What Settings shows. Each section's `changed` says that it holds other values than the
/// recommended ones.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct More {
    pub proton: ProtonSettings,
    pub folders: FolderSettings,
    pub updates: UpdateSettings,
    pub advanced: AdvancedSettings,
    pub window: WindowSettings,
    /// The control whose last change could not be saved, which says so beside it.
    pub unsaved: Option<Spot>,
}

/// A control of Settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    ProtonVersion,
    Switch(ProtonSwitch),
    Variables,
    /// Adds and removes the extra folders.
    ExtraFolders,
    /// The writable switch of the folder at this index into [`FolderSettings::extra`].
    Writable(usize),
    DailyCheck,
    Sandbox,
    /// The preset on Play.
    Preset,
    /// The row at this index into [`AdvancedSettings::profile`].
    ProfileSetting(usize),
    InterfaceSize,
    StartMaximized,
    /// The section's "Back to recommended".
    Recommended(Section),
}

/// How the window itself is drawn and opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowSettings {
    /// Index into [`INTERFACE_SIZES`] of the size the person keeps. The window draws the largest
    /// one its display has room for where that is smaller.
    pub interface_size: usize,
    pub start_maximized: bool,
    /// The interface size is another than the recommended one.
    pub size_changed: bool,
    /// Start maximized is another than recommended.
    pub maximized_changed: bool,
}

impl Default for WindowSettings {
    /// As designed: 100 percent, and the window at its own size.
    fn default() -> Self {
        Self {
            interface_size: RECOMMENDED_INTERFACE_SIZE,
            start_maximized: false,
            size_changed: false,
            maximized_changed: false,
        }
    }
}

/// The sizes the whole interface can be drawn at, in percent of its design.
pub const INTERFACE_SIZES: [u16; 6] = [75, 90, 100, 110, 125, 150];
/// Where 100 percent stands in [`INTERFACE_SIZES`].
const RECOMMENDED_INTERFACE_SIZE: usize = 2;

/// The index into [`INTERFACE_SIZES`] of the size nearest to `percent`: a settings file can hold
/// any number.
pub(crate) fn interface_size_near(percent: u16) -> usize {
    INTERFACE_SIZES
        .iter()
        .enumerate()
        .min_by_key(|(_, size)| size.abs_diff(percent))
        .map_or(RECOMMENDED_INTERFACE_SIZE, |(index, _)| index)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProtonSettings {
    /// The builds to pick from. Without one the version row says nothing.
    pub builds: Vec<ProtonBuild>,
    /// Index into `builds`; one past the end stands for the last.
    pub chosen: usize,
    /// The switches that are on.
    pub on: BTreeSet<ProtonSwitch>,
    /// Extra environment variables for the game, in the order they are shown.
    pub variables: Vec<Variable>,
    pub changed: bool,
    /// Why OPEN WINECFG and RESET can't be used now, beside them; `None` while they can.
    pub unavailable: Option<String>,
    /// What the last reset of the Windows folder kept, beside RESET.
    pub reset_done: Option<String>,
    /// Why the last reset failed, beside RESET in the error colour.
    pub reset_failure: Option<String>,
    /// Why winecfg failed, beside OPEN WINECFG in the error colour.
    pub winecfg_failure: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProtonBuild {
    pub name: String,
    /// Why it cannot be used, shown while it is the chosen one.
    pub refused: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ProtonSwitch {
    /// Wine's Wayland driver reads the mouse without the desktop's acceleration.
    RawInput,
    /// Wine's Wayland driver draws no frame around the game's window.
    NoFrame,
    Hdr,
    Ntsync,
}

impl ProtonSwitch {
    /// In the order the window lists them.
    pub const ALL: [Self; 4] = [Self::RawInput, Self::NoFrame, Self::Hdr, Self::Ntsync];
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Variable {
    pub name: String,
    pub value: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FolderSettings {
    /// The data folder in use; `None` until it is known.
    pub data_folder: Option<PathBuf>,
    /// Why the data folder cannot be used.
    pub data_folder_problem: Option<String>,
    pub extra: Vec<ExtraFolder>,
    pub changed: bool,
    /// No window to choose this folder in: the person types its path, and the sentence says why.
    pub typing: Option<(FolderBox, String)>,
}

/// The folder a box to type a path in is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderBox {
    Data,
    /// One the game may reach beside its own, to add.
    Extra,
}

/// A folder the game may reach beside its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtraFolder {
    pub path: PathBuf,
    pub writable: bool,
    /// Why the sandbox cannot show it to the game.
    pub problem: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateSettings {
    /// This launcher's version.
    pub launcher: String,
    /// The official larp the next start uses on this computer's card, and the chosen Proton build;
    /// `None` where there is none.
    pub larp: Option<String>,
    pub proton: Option<String>,
    /// What the last or the running check found.
    pub news: Option<String>,
    pub daily: bool,
    pub changed: bool,
    /// The newer larp and Proton the person can take. Play shows the first of them too.
    pub offers: Vec<Offer>,
    pub new_launcher: Option<NewLauncher>,
}

/// What an [`Offer`] brings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Offered {
    /// larp's official release, whichever build is chosen.
    Larp,
    Proton,
}

/// A newer version that is installed only once the person takes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub what: Offered,
    pub version: String,
    /// Its name and version, and the question.
    pub sentence: String,
    /// What else to know before taking it; empty where there is nothing.
    pub notes: String,
    /// The download, in bytes.
    pub size: u64,
    /// The person took it while a game runs: it waits for the game's end.
    pub waits: bool,
    /// Why the last press did not take it.
    pub problem: Option<String>,
}

/// A newer version of this launcher.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewLauncher {
    pub sentence: String,
    /// How far its download is, or how it ended.
    pub line: Option<String>,
    /// The line says why it failed.
    pub failed: bool,
    pub action: LauncherAction,
}

/// What the button beside a newer launcher does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LauncherAction {
    /// There is no button: the file is there, or none can be had now.
    None,
    /// Downloads this many bytes.
    Get(u64),
    Cancel,
}

impl Default for UpdateSettings {
    /// The first start: nothing downloaded yet, the daily check on.
    fn default() -> Self {
        Self {
            launcher: env!("CARGO_PKG_VERSION").to_owned(),
            larp: None,
            proton: None,
            news: None,
            daily: true,
            changed: false,
            offers: Vec::new(),
            new_launcher: None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AdvancedSettings {
    pub sandbox_off: bool,
    /// The picture profile's settings, one by one.
    pub profile: Vec<ProfileSetting>,
    pub changed: bool,
}

/// One setting of the picture profile and the values it can take.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileSetting {
    pub name: String,
    pub choices: Vec<String>,
    /// Index into `choices`; one past the end stands for the last.
    pub chosen: usize,
    pub source: Source,
    /// Why the person's change does not reach the game.
    pub problem: Option<String>,
}

/// Who says that a profile's setting is right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// larp's own recommendation.
    Larp,
    /// Measured by the launcher's makers.
    Measured,
    /// Changed by the person.
    Person,
}

/// The logs of the game's last starts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Logs {
    /// Newest first.
    pub runs: Vec<Run>,
    /// Index into `runs`; one past the end stands for the last.
    pub chosen: usize,
    /// The chosen run's log.
    pub text: LogText,
}

/// One start of the game.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub started: SystemTime,
    /// `None` where nobody recorded it.
    pub ending: Option<Ending>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    /// The person stopped the game.
    Stopped,
    /// The game ended by itself without an error.
    Closed,
    /// The game ended by itself with an error.
    Crashed,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum LogText {
    /// No run is chosen.
    #[default]
    None,
    Reading,
    Read(LogLines),
    Unreadable,
}

/// A log's text and where each of its lines starts. Cloning it copies no text, and two copies of
/// one compare equal without reading it.
#[derive(Clone, Debug, Eq)]
pub struct LogLines(Arc<Lines>);

impl PartialEq for LogLines {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.0 == other.0
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Lines {
    text: Box<str>,
    /// The byte where each line starts, and one past the end.
    starts: Box<[usize]>,
}

impl LogLines {
    /// Splits `text` at its line ends. A last line without one counts as a line too.
    #[must_use]
    pub fn new(text: String) -> Self {
        let mut starts: Vec<usize> = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(at, _)| at + 1))
            .collect();
        if starts.last() != Some(&text.len()) {
            starts.push(text.len());
        }
        Self(Arc::new(Lines {
            text: text.into_boxed_str(),
            starts: starts.into_boxed_slice(),
        }))
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.0.starts.len().saturating_sub(1)
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The line at `index` without its line end.
    #[must_use]
    pub fn line(&self, index: usize) -> Option<&str> {
        let start = *self.0.starts.get(index)?;
        let end = *self.0.starts.get(index.checked_add(1)?)?;
        let line = self.0.text.get(start..end)?;
        Some(line.strip_suffix('\n').unwrap_or(line))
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
    /// A path that can be played, with a sentence of its own in place of how it was found.
    Told {
        path: PathBuf,
        sentence: String,
    },
    /// Nothing that can be played, and the sentence that says why and what to do.
    Refused {
        path: Option<PathBuf>,
        sentence: String,
    },
    /// A search from the path in this slot is under way; `slow` once it took longer than a person
    /// waits without a word.
    Searching {
        path: PathBuf,
        slow: bool,
    },
    /// Several paths fit and none is taken: the person picks one from the list.
    Several {
        path: Option<PathBuf>,
        sentence: String,
        matches: Vec<Match>,
    },
    /// No window to choose in: the person types the path.
    Typing {
        sentence: String,
        /// What the slot held before, which it holds again once the box closes without a new path.
        earlier: Box<Self>,
    },
}

impl Slot {
    /// What the slot holds, whether a box to type in stands over it or not.
    pub(super) fn beneath(&self) -> &Self {
        match self {
            Self::Typing { earlier, .. } => earlier,
            other => other,
        }
    }

    pub(super) fn beneath_mut(&mut self) -> &mut Self {
        match self {
            Self::Typing { earlier, .. } => earlier,
            other => other,
        }
    }

    /// The path the slot shows, whether the game can be played with it or not.
    pub(super) fn shown_path(&self) -> Option<&Path> {
        match self {
            Self::Filled { path, .. } | Self::Told { path, .. } | Self::Searching { path, .. } => {
                Some(path)
            }
            Self::Refused { path, .. } | Self::Several { path, .. } => path.as_deref(),
            Self::Empty | Self::NotFound | Self::Typing { .. } => None,
        }
    }

    /// The path the game can be played with, where the slot holds one.
    #[must_use]
    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::Filled { path, .. } | Self::Told { path, .. } => Some(path),
            Self::Empty
            | Self::NotFound
            | Self::Refused { .. }
            | Self::Searching { .. }
            | Self::Several { .. }
            | Self::Typing { .. } => None,
        }
    }
}

/// One path of a [`Slot::Several`] list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    pub path: PathBuf,
    /// How it was found; `None` where the list's sentence says it.
    pub origin: Option<Origin>,
}

/// How a path came into its slot. Where it was found is told from the chosen game folder, or from
/// the folder the chosen exe lies in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Chosen,
    FoundInside,
    FoundBeside,
    FoundAbove,
    /// The game folder, found in the folder the person chose.
    FoundBelow,
}

/// Which of the two slots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Folder,
    Exe,
}

/// What the launcher is doing. A missing folder or exe keeps Play disabled in every stage but
/// [`Running`](Self::Running), where the game can always be stopped.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    #[default]
    Ready,
    /// Ready, with one sentence of advice in place of "Ready to play!".
    Advised(String),
    /// The system check has not answered yet.
    Checking,
    /// A save operation is reading the store; Play waits for it.
    CheckingSaves,
    /// Something besides the two files is missing: one sentence naming it and how to fix it.
    Blocked(String),
    /// Everything the start needs is being brought into the data folder; Cancel stops it.
    Getting(Getting),
    /// The game's processes run, and Play stops them.
    Running(Running),
    /// The last Play did not start the game: one sentence saying why and what to do, in the error
    /// colour. Play tries again from what is there.
    Failed(String),
    /// The person stopped the game.
    Stopped,
    /// The game ended by itself without an error.
    Closed,
    /// The game ended by itself. Holds the log's lines, of which the last ones are shown.
    Crashed(Vec<String>),
}

/// What is brought before the start.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Getting {
    /// On a first start, how much is downloaded and how long it takes, above the list.
    pub about: Option<String>,
    /// Beside the list, how long is left once the rate says it.
    pub eta: Option<String>,
    pub steps: Vec<Step>,
}

/// One thing that is fetched or built before the first start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    /// Its name and version as the window says them.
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
    /// The connection dropped, and the download goes on by itself with the bytes it has.
    Reconnecting {
        done: u64,
    },
    Checking,
    Unpacking,
    /// A step without a byte count, such as the Windows folder.
    Preparing,
    Done,
}

/// A game that runs, and what holds while it does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Running {
    pub phase: Phase,
    /// One sentence each, under the line beside Play, for as long as it holds.
    pub lines: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// The process started, and larp has said nothing yet.
    Starting,
    /// larp prepares shaders: the share done in percent, rounded down.
    Shaders(u8),
    /// The game shows pictures.
    Playing,
    /// Stop was pressed, and the game's processes are ending.
    Stopping,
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
    /// The chosen profile's own line, under its name.
    pub line: Option<String>,
    /// The warning that the card has less video memory than the profile needs.
    pub short: Option<String>,
    /// The frames measured for the profile, with the card they were measured on.
    pub frames: Option<String>,
    /// What the computer lacks for busy scenes, and a chosen profile that is gone.
    pub advice: Vec<String>,
    /// The computer the profile is picked for.
    pub computer: Option<String>,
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
    /// The lightest one, as nobody could say which card there is, or how much memory this one has.
    Unknown {
        card: Option<String>,
    },
}

/// What a person asked for. The window changes nothing by itself: it shows the next [`Screen`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    ChooseFolder,
    ChooseExe,
    /// A path typed into a [`Slot::Typing`], confirmed with Enter or by leaving the box.
    Typed(Which, PathBuf),
    /// The box of a [`Slot::Typing`] was closed without a new path in it.
    StopTyping(Which),
    /// Index into the [`Slot::Several`] list of that slot.
    PickMatch(Which, usize),
    Play,
    Stop,
    /// The person closed the window while the game ran and chose to stop it.
    StopAndClose,
    CancelGetting,
    Allow(Access, bool),
    /// Index into [`Picture::profiles`].
    PickProfile(usize),
    /// The button of [`CrashNews::fix`].
    ApplyFix,
    CopyReport,
    OpenFullLog,
    OpenBuilds,
    OpenMods,
    Mod(ModAction),
    OpenSaves,
    Saves(u64, SaveAction),
    OpenLogs,
    /// To Settings, on the part it showed last.
    OpenSettings,
    /// From any other place to Play.
    Back,
    ShowSection(Section),
    /// "Back to recommended" of a section.
    Recommended(Section),
    /// Index into [`ProtonSettings::builds`].
    PickProton(usize),
    ProtonSwitch(ProtonSwitch, bool),
    OpenWinecfg,
    /// The person confirmed the reset of the game's Windows folder.
    ResetWindowsFolder,
    /// A variable whose name and value the table of settings takes.
    AddVariable(Variable),
    /// Index into [`ProtonSettings::variables`].
    RemoveVariable(usize),
    ChooseDataFolder,
    AddExtraFolder,
    /// A path typed into the box of [`FolderSettings::typing`].
    TypedFolder(FolderBox, PathBuf),
    /// That box was closed without a new path in it.
    StopTypingFolder(FolderBox),
    /// Index into [`FolderSettings::extra`].
    ExtraWritable(usize, bool),
    RemoveExtraFolder(usize),
    CheckUpdates,
    DailyCheck(bool),
    /// The person takes the offer of this version.
    TakeOffer(Offered, String),
    /// Downloads the newer launcher.
    GetLauncher,
    CancelLauncher,
    /// Indices into [`AdvancedSettings::profile`] and that setting's choices.
    PickProfileSetting(usize, usize),
    /// `true` only after the person confirmed it.
    SandboxOff(bool),
    /// Index into [`INTERFACE_SIZES`].
    InterfaceSize(usize),
    StartMaximized(bool),
    /// Index into [`Logs::runs`].
    PickLog(usize),
    /// The build Play starts from now on.
    ChooseBuild(BuildRef),
    /// The build to install or update, with the consent its card showed: `true` only after the
    /// person answered the warning that SixStar does not check the build with install.
    InstallBuild(BuildRef, String, bool),
    /// The build the person confirmed the removal of, with the consent its card showed.
    RemoveBuild(BuildRef, String),
    /// Asks every build's repository for its newest release.
    CheckBuilds,
    /// Stops the install under way.
    CancelBuild,
    OpenBuildSheet,
    CloseBuildSheet,
    /// The button beside the advice that runs its fix with administrator rights.
    Elevate,
}

/// What the person chooses in the system's own window to choose in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    /// The game folder or the game exe.
    Slot(Which),
    DataFolder,
    /// A folder the game may reach beside its own.
    ExtraFolder,
    ModFile,
    ModFolder,
}
