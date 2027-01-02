//! What the window shows and what a person did in it, with nothing about how it is drawn.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use super::saves::{SaveAction, SavesPage};
use super::words;
use crate::engine::list::{
    Control as SettingControl, DefaultValue, Destination, F10, Heading, split_custom,
};
use crate::engine::preset::{PresetOrigin, PresetSource};
use crate::engine::request::Site;
use crate::engine::state::{Settings, SourcePart, history};
use crate::engine::update::LauncherOffer;

/// Everything the window shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Screen {
    pub folder: Slot,
    pub exe: Slot,
    pub stage: Stage,
    /// What the sandbox lets the game use.
    pub allowed: BTreeSet<Access>,
    /// What the game under way was started with; `None` while none is.
    pub given: Option<Given>,
    /// Which places cannot be used because something is wrong, not because they wait.
    pub faults: Faults,
    pub picture: Picture,
    /// The builds Play can start, on Play's cards, its build sheet and the Builds page. Boxed so
    /// that a [`Screen`] stays small on the stack, like [`More::graphics`].
    pub builds: Box<Builds>,
    /// The Builds page's "Request a build" row at its foot.
    pub request: Request,
    pub saves: SavesPage,
    pub mods: Mods,
    /// Boxed so that a [`Screen`] stays small on the stack, like [`More::graphics`].
    pub storage: Box<StoragePage>,
    pub steam: Box<SteamPage>,
    /// How far the computer is from the first game, which the six stars show.
    pub ready: Readiness,
    /// The share of the shaders compiled now shown so far, in thousandths: a growing total never
    /// makes it go back until the real share passes it, and a new batch starts anew.
    pub shaders_share: Option<u16>,
    /// The place in front; the others keep what they show.
    pub page: Page,
    pub more: More,
    pub logs: Box<Logs>,
    /// The window closes: the person asked for it while the game ran, and the game has ended.
    pub close: bool,
    /// The window takes the whole screen: the person asked for that at each start, and this is
    /// the first screen of one.
    pub maximize: bool,
    /// The system the window runs on, which decides its permanent lines and whether the sandbox's
    /// switches and pages are there.
    pub platform: Platform,
    /// The system check has answered: the first screen after it is the new program's first usable
    /// state. macOS runs no check, so it is answered from the start.
    pub check_answered: bool,
    /// The graphics card the game runs on, where its maker's cards are untested on Linux.
    pub untested_card: Option<UntestedCard>,
    /// The button beside the advice in front that fixes it with administrator rights.
    pub elevate: Elevate,
    /// What the panel after a crash says beside the log's lines and offers.
    pub crash: CrashNews,
    /// The figures of the newest run, as long as larp's log gave them.
    pub last_game: Option<LastGame>,
    /// What the last start left out of what the person saved, in one sentence, until the next one.
    pub left_out: Option<String>,
    /// All play time and the newest run, as the data folder's record holds them; `None` while it
    /// has no run or cannot be read.
    pub play_time: Option<PlayTime>,
    /// Why the backup after the last game failed, beside how that game ended.
    pub no_backup: Option<String>,
    /// The question about larp settings changed in the game or another program.
    pub changes: Box<ChangesQuestion>,
    /// The question whether a save replaces the file that lies at its place.
    pub replacing: Option<ReplaceQuestion>,
    /// Bringing another port's things over: the card on Play, the list, the copy and the result.
    pub move_in: Box<MoveIn>,
}

/// What the window shows of bringing another port's things over.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MoveIn {
    /// The card on Play under the two slots: what was found, while the offer stands.
    pub offer: Option<MoveInCard>,
    /// The list, as the question box over the page.
    pub list: Option<MoveInList>,
    /// The copy under way, in the card's place.
    pub copying: Option<MoveInCopy>,
    /// What came over and what did not, in the card's place, until the page is left or something
    /// else is done on it.
    pub result: Option<MoveInResult>,
}

/// The card of the offer: what was found, and the sentence in place of BRING OVER when SixStar
/// cannot bring it over yet.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MoveInCard {
    pub line: String,
    pub summary: String,
    pub pick: String,
}

/// The list: its rows as the eye reads them, top to bottom.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MoveInList {
    pub rows: Vec<MoveInRow>,
    pub source: String,
    /// Why BRING OVER cannot start now; empty while it can.
    pub problem: String,
    /// SixStar knows the game or a source names it.
    pub ready: bool,
    /// The look's word while it runs or found nothing, or that its time ran out.
    pub note: String,
    /// The one warning before the mods while one is checked; empty otherwise.
    pub warning: String,
}

/// One row of the list, with the heading that stands above it when it does.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the row's four states differ"
)]
pub struct MoveInRow {
    /// The group heading above this row; empty where none stands.
    pub heading: String,
    /// The row's name line.
    pub name: String,
    /// The source of the row, shown at its right when several sources hold something.
    pub source: String,
    /// The second line: a path, the reason the row is gray, or empty.
    pub line: String,
    pub off: bool,
    /// The row has a check mark the person changes; false for the line without a mark.
    pub toggle: bool,
    pub checked: bool,
    /// The row cannot be taken.
    pub gray: bool,
}

/// The copy under way: the step's word and how far it is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MoveInCopy {
    pub word: String,
    pub done: u64,
    pub total: u64,
}

/// What BRING OVER did, in the card's place.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MoveInResult {
    /// What came over, in one line.
    pub line: String,
    /// What else to know of it: a save left on the Saves page, files left out, a cancel.
    pub notes: Vec<String>,
    /// What did not come, each with its reason.
    pub missed: Vec<String>,
    /// CLEAN UP and LATER stand: something came and the clean-up is offered.
    pub clean_up: bool,
}

/// What the person asked of the offer, the list, the copy or the result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveInAction {
    /// The card's BRING OVER: opens the list.
    OpenList,
    /// The card's NO THANKS.
    NoThanks,
    /// The Saves page's BRING OVER: looks anew.
    Look,
    /// A row of the list, by its index, and whether it is now checked.
    Toggle(usize, bool),
    /// The list's BRING OVER.
    BringOver,
    /// The list's CHOOSE A FOLDER.
    ChooseFolder,
    /// The list's CANCEL, and Escape over it.
    Cancel,
    /// The copying bar's CANCEL, and Escape while it copies.
    Stop,
    /// The result's CLEAN UP.
    CleanUp,
    /// The result's LATER.
    Later,
}

/// Whether a save replaces the file that lies at its place, a question over every page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplaceQuestion {
    /// Counts the questions, so that each is asked and answered once.
    pub number: i32,
    pub title: String,
    pub text: String,
}

impl Default for Screen {
    /// The first start on this system: nothing chosen yet, sound and controller allowed.
    fn default() -> Self {
        Self {
            folder: Slot::default(),
            exe: Slot::default(),
            stage: Stage::default(),
            allowed: BTreeSet::from([Access::Sound, Access::Controller]),
            given: None,
            faults: Faults::default(),
            picture: Picture::default(),
            builds: Box::new(Builds::default()),
            request: Request::default(),
            saves: SavesPage::default(),
            mods: Mods::default(),
            storage: Box::default(),
            steam: Box::default(),
            ready: Readiness::default(),
            shaders_share: None,
            page: Page::default(),
            more: More::default(),
            logs: Box::default(),
            close: false,
            maximize: false,
            platform: Platform::THIS,
            check_answered: false,
            untested_card: None,
            elevate: Elevate::default(),
            crash: CrashNews::default(),
            last_game: None,
            left_out: None,
            play_time: None,
            no_backup: None,
            changes: Box::default(),
            replacing: None,
            move_in: Box::default(),
        }
    }
}

impl Screen {
    /// Whether the sandbox holds the game, by the switch and by the game under way.
    pub(crate) fn fence(&self) -> Fence {
        let off = self.more.advanced.sandbox_off;
        match self.given.as_ref().map(|given| given.sandbox_off) {
            Some(true) if !off => Fence::OnNext,
            Some(false) if off => Fence::OffNext,
            _ if off => Fence::Off,
            _ => Fence::On,
        }
    }
}

/// Whether the sandbox holds the game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fence {
    On,
    Off,
    /// The switch is on, and the game under way was started without the sandbox.
    OnNext,
    /// The switch is off, and the game under way was started inside the sandbox.
    OffNext,
}

/// What a game was started with of the switches that protect the person. A change made since does
/// not reach that game.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Given {
    pub sandbox_off: bool,
    pub allowed: BTreeSet<Access>,
    /// The extra folders, and whether the game may write to each.
    pub extra: BTreeMap<PathBuf, bool>,
}

impl Given {
    /// Whether the game can use `access`: without the sandbox nothing keeps it from it.
    pub(crate) fn uses(&self, access: Access) -> bool {
        self.sandbox_off || self.allowed.contains(&access)
    }

    /// Whether the game can write to the extra folder `path`; `None` for one it does not see.
    pub(crate) fn writes(&self, path: &Path) -> Option<bool> {
        if self.sandbox_off {
            return Some(true);
        }
        self.extra.get(path).copied()
    }
}

/// The places whose sentence tells of a fault: the settings or the data folder cannot be opened, or
/// what the place keeps there cannot be read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Faults {
    pub builds: bool,
    pub mods: bool,
}

/// The question about settings changed in the game: each changed option and whether it can be
/// answered now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChangesQuestion {
    pub showing: bool,
    /// Keep or go back is being carried out.
    pub busy: bool,
    /// Why the last answer could not be carried out.
    pub problem: Option<String>,
    pub rows: Vec<ChangedOption>,
}

/// One option whose value in larp's file differs from SixStar's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChangedOption {
    pub label: String,
    /// SixStar's value, as the person reads it.
    pub sixstar: String,
    /// The value in larp's file, as the person reads it.
    pub game: String,
}

/// What is known of a crash.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CrashNews {
    /// What larp documents for its exit code or its last words.
    pub meaning: Option<String>,
    /// The cause of a known crash, with what the person can do where no button does it.
    pub cause: Option<String>,
    /// The one setting whose change ends the crash and its new value, as Settings shows them: a
    /// button changes it and starts the game again.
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
    /// The status tells of a window to choose a mod in that has not answered.
    pub choosing: bool,
    pub problem: Option<String>,
    pub warning: Option<ModWarning>,
    /// A box to type a local mod's path in, where no chooser opened, and why it is there.
    pub typing: Option<ModTyping>,
    /// The key of a listed mod whose INSTALL waits on the question before the first install of a
    /// listed mod on Windows.
    pub consent: Option<String>,
    /// How many `.dll` and `.asi` files larp loads of its own from `%LOCALAPPDATA%\larp\mods`;
    /// `None` when that folder is gone, unreadable or holds none.
    pub other_mods: Option<usize>,
}

/// A box to type a local mod's path in, where no window to choose in opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModTyping {
    /// The chooser was for a folder, else for a file.
    pub folder: bool,
    /// Why the box stands in place of the chooser.
    pub why: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is an independent mark of one card"
)]
pub struct ModCard {
    pub key: String,
    /// The card's own name across a change of the list: the list id of a listed mod, or the slot
    /// of a local one.
    pub id: String,
    pub name: String,
    pub line: String,
    pub source: String,
    /// The licence and the credits of a listed mod, for the maker line's tip.
    pub credits: String,
    /// Who made a listed mod; empty when the list names none.
    pub maker: String,
    /// The heading a listed mod stands under; "Other" without one.
    pub group: String,
    /// The list says the mod was tried in the real game and works.
    pub tested: bool,
    /// A listed card whose installed version is not the list's, or whose needs differ.
    pub update: bool,
    /// The list calls the installed mod malware: once off, its switch can't be pressed.
    pub blocked: bool,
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
    /// A path typed into the box a chooser that did not open left.
    Typed(PathBuf),
    /// That box closed without a path.
    StopTyping,
    Discard(i32),
    Confirm(i32),
    /// The answer to the question before the first install of a listed mod on Windows: `true`
    /// installs the mod that waited for it.
    ConfirmInstall(bool),
    /// The button of the line about the mods larp loads from another folder.
    OpenOtherFolder,
    Install(String),
    Update(String),
    Enable(String, bool),
    Remove(String),
    Cancel(String),
}

/// A part of the data folder the Storage page lists, in the order it lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageKind {
    GameData,
    Proton,
    WindowsFolder,
    ShaderCache,
    DownloadedUpdates,
    Logs,
}

impl StorageKind {
    /// The parts the Storage page lists on `platform`, in their order: those the system has.
    #[must_use]
    pub fn for_platform(platform: Platform) -> &'static [Self] {
        match platform {
            Platform::Linux => &[
                Self::GameData,
                Self::Proton,
                Self::WindowsFolder,
                Self::ShaderCache,
                Self::DownloadedUpdates,
                Self::Logs,
            ],
            Platform::Windows => &[
                Self::GameData,
                Self::ShaderCache,
                Self::DownloadedUpdates,
                Self::Logs,
            ],
            // Nothing the Storage page counts is this system's yet.
            Platform::MacOs => &[],
        }
    }
}

/// The parts the Storage page offers a CLEAR control for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageClear {
    ShaderCache,
    DownloadedUpdates,
    Logs,
}

impl StorageClear {
    /// The part this clears.
    #[must_use]
    pub fn part(self) -> StorageKind {
        match self {
            Self::ShaderCache => StorageKind::ShaderCache,
            Self::DownloadedUpdates => StorageKind::DownloadedUpdates,
            Self::Logs => StorageKind::Logs,
        }
    }
}

/// One installed build under Game data, with its own size.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StorageBuild {
    pub name: String,
    pub bytes: u64,
}

/// One part of the data folder as the Storage page shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoragePart {
    pub part: StorageKind,
    /// The bytes the current count has for it; `None` until that count reaches it.
    pub bytes: Option<u64>,
    /// The installed managed builds under Game data, each with its own size; empty elsewhere.
    pub builds: Vec<StorageBuild>,
    /// Its folder is there, so a click on its row opens it.
    pub openable: bool,
}

/// A line under the Storage page's rows: what a clear freed or left, or what failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StorageLine {
    pub text: String,
    /// Shown in the error colour: what could not be done.
    pub error: bool,
}

/// The Storage page: the parts the system has, as one count has them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoragePage {
    /// One row per part, in the order the page lists them.
    pub parts: Vec<StoragePart>,
    /// The bytes of the same count as the rows whose size is known.
    pub total: u64,
    /// A count is under way: a row without a size has not been counted yet.
    pub counting: bool,
    /// The part a CLEAR is clearing now.
    pub clearing: Option<StorageClear>,
    /// What the page says under the rows: the last clear's answer, or why an action failed.
    pub lines: Vec<StorageLine>,
    /// Why CLEAR cannot be pressed now, one line; `None` while it can.
    pub blocked: Option<String>,
}

impl Default for StoragePage {
    fn default() -> Self {
        Self {
            parts: StorageKind::for_platform(Platform::THIS)
                .iter()
                .copied()
                .map(|part| StoragePart {
                    part,
                    bytes: None,
                    builds: Vec::new(),
                    openable: false,
                })
                .collect(),
            total: 0,
            counting: false,
            clearing: None,
            lines: Vec::new(),
            blocked: None,
        }
    }
}

/// A line the Add to Steam page says under its button.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SteamLine {
    pub text: String,
    /// Shown in the error colour: what could not be done.
    pub error: bool,
}

/// The Add to Steam page: the press under way and what the last one found and did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SteamPage {
    /// A press is under way.
    pub working: bool,
    /// Every Steam account already holds SixStar's entry, so its button is spent.
    pub added: bool,
    /// What the last press found and did, one line per account when there are several.
    pub lines: Vec<SteamLine>,
    /// The command to copy when Flatpak Steam lacks the permission its shortcut needs; empty
    /// otherwise.
    pub command: String,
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
/// releases that the signed list offers this computer, then the own builds the person added.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Builds {
    pub cards: Vec<BuildCard>,
    /// The consent token each card showed, in `cards` order: an install or removal runs only
    /// while the build, its source and its install target are those the token was made from.
    pub consents: Vec<String>,
    /// Index into `cards` of the build Play starts; `cards.len()` when no card stands for the
    /// chosen build (its own entry cannot be read), so no card is marked in use.
    pub chosen: usize,
    /// The one-line name of the chosen build while no card stands for it; `None` otherwise.
    pub chosen_missing: Option<String>,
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
    /// What an own build's card carries beyond an ordinary card, by its index in `cards`.
    pub own: BTreeMap<usize, OwnCard>,
    /// The ADD BUILD box on the Builds page, and the question it asks before any host is asked.
    pub add: AddBuild,
    /// Counts the asks to show a card an entered link is already of; [`Self::reveal_card`] names
    /// it, by its index in `cards`.
    pub reveal: u64,
    pub reveal_card: Option<usize>,
    /// Counts the presses of Play that ask whether to play the chosen build although the list
    /// calls its version broken; its card says why.
    pub broken_asked: u64,
}

impl Default for Builds {
    /// larp's official release alone, chosen, before anything about it is known.
    fn default() -> Self {
        Self {
            cards: vec![BuildCard::official(None, false)],
            consents: vec![String::new()],
            chosen: 0,
            chosen_missing: None,
            sheet: false,
            unavailable: None,
            checking: false,
            busy: false,
            hidden_work: None,
            own: BTreeMap::new(),
            add: AddBuild::default(),
            reveal: 0,
            reveal_card: None,
            broken_asked: 0,
        }
    }
}

/// What an own build's card carries beyond an ordinary card: the file rows, the program rows,
/// the OTHER FILE button and the remove question's words, all made by the worker.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OwnCard {
    /// The card shows "Which file?" (or "Which file of <version>?") with these rows, in the
    /// host's order; `None` when the card shows no file list.
    pub file_choice: Option<FileChoice>,
    /// The card shows "Which program?" with these paths below the release root, in the archive's
    /// order.
    pub program_choice: Option<Vec<String>>,
    /// The quiet OTHER FILE button stands beside INSTALL or UPDATE, showing the file rows again.
    pub other_file: bool,
    /// The card has its yes: no add question before INSTALL or USE.
    pub confirmed: bool,
    /// The remove question's title and text, made in `words`.
    pub remove_title: String,
    pub remove_text: String,
}

/// An own build's file list: its heading ("Which file?", or "Which file of <version>?" for a rule
/// that matched no file or two in a newer release) and its rows in the host's order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileChoice {
    pub title: String,
    pub rows: Vec<FileRow>,
}

/// One row of a file list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileRow {
    pub name: String,
    pub size: u64,
}

/// The ADD BUILD box on the Builds page, and the question it asks before any host is asked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AddBuild {
    /// The box stands over the cards.
    pub open: bool,
    /// The link the box holds; kept when CANCEL returns from the question.
    pub link: String,
    /// Why the link under the field cannot be used; empty while it can.
    pub refused: String,
    /// The question to ask before adding, its title and text made in `words`.
    pub question: Option<BuildQuestion>,
}

/// The question before an own build is added: `Add <name>?` and the warning.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildQuestion {
    /// The repository the question adds, as `https://host/owner/name`.
    pub repository: String,
    pub title: String,
    pub text: String,
}

/// The Builds page's "Request a build" row at its foot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Request {
    /// A press is asking GitHub which site to open: the button shows a spinner, and a second
    /// press does nothing.
    pub asking: bool,
    /// No browser opened on the last press: the site whose page was to open, named under the
    /// button.
    pub failed: Option<Site>,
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
    /// What INSTALL, UPDATE or REPAIR downloads: the newest release its maker's repository or the
    /// person's link offers, where it differs from the installed one or has not been installed yet.
    pub offer: Option<BuildOffer>,
    /// Installing or updating it asks first whether to take a build SixStar does not check.
    pub ask_first: bool,
    /// What is being done to it now.
    pub work: Option<BuildWork>,
    /// Why the last look-up, install or removal of it failed.
    pub problem: Option<String>,
    /// The card is a gray one: the build is not for this computer, the first check has not said
    /// yet, or the list drops it and it is blocked or not installed.
    pub gray: bool,
    /// Why the build is not for this computer, under its line on a gray card or a tried one, or
    /// what the list says of an installed one it drops; empty where neither holds.
    pub reason: String,
    /// What the chosen card says in place of the reason while the build does not fit and is not
    /// tried; empty otherwise.
    pub sentence: String,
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
            gray: false,
            reason: String::new(),
            sentence: String::new(),
        }
    }

    /// Whether Play can start it once it is chosen: larp's official release, which Play brings
    /// itself, an own build the person added that is installed, or an installed build the signed
    /// list names for this computer or the person agreed to try.
    #[must_use]
    pub fn can_start(&self) -> bool {
        match self.source {
            BuildSource::Official => true,
            BuildSource::Maker | BuildSource::Own => self.installed && !self.gray,
            BuildSource::Soon | BuildSource::Unlisted => false,
        }
    }
}

/// Where a build comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuildSource {
    /// larp's official release, which Play itself downloads and checks against the signed list: it
    /// can always be chosen, and asks nothing.
    Official,
    /// A build the person added by its repository link: its maker's newest release, unchecked.
    Own,
    /// Its maker's newest release in the repository the signed list in use names, or an installed
    /// build that a list named once.
    Maker,
    /// A build the signed list names that this launcher cannot start yet: a gray card that
    /// nothing can be asked, downloaded, chosen or kept for.
    Soon,
    /// The chosen build, which the signed list no longer names and which is not installed: it cannot
    /// be installed or started, and shows only while it is the chosen one. An installation a
    /// removed own build left behind shows here too, removable.
    Unlisted,
}

/// A release that can be installed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildOffer {
    pub version: String,
    /// The download, in bytes.
    pub size: u64,
    /// The installed release has files missing or changed, so installing it again repairs it.
    pub repair: bool,
    /// The maker replaced the file under the installed version's tag, so this is an update.
    pub changed: bool,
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

/// A part of Settings: a tab, or a group of rows on one. Each has a way back to its recommended
/// values of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Graphics,
    Proton,
    /// The sandbox and the lists SixStar refuses by, on the Proton tab.
    Safety,
    Storage,
    /// The data folder and the extra folders, on the Storage tab.
    Folders,
    Updates,
    /// Where the downloads come from, on the Updates tab.
    Sources,
    Launcher,
}

impl Section {
    /// Every tab with its groups under it, in the order the window lists them.
    pub const ALL: [Self; 8] = [
        Self::Graphics,
        Self::Proton,
        Self::Safety,
        Self::Storage,
        Self::Folders,
        Self::Updates,
        Self::Sources,
        Self::Launcher,
    ];

    /// The tab it stands on: itself, for one that is a tab.
    #[must_use]
    pub fn tab(self) -> Self {
        match self {
            Self::Safety => Self::Proton,
            Self::Folders => Self::Storage,
            Self::Sources => Self::Updates,
            Self::Graphics | Self::Proton | Self::Storage | Self::Updates | Self::Launcher => self,
        }
    }
}

impl Page {
    /// Whether the tab of `section` is in front, on that section or on another of its groups.
    #[cfg(any(target_os = "linux", windows))]
    pub(crate) fn shows(self, section: Section) -> bool {
        matches!(self, Self::Settings(shown) if shown.tab() == section.tab())
    }
}

/// What Settings shows. Each section's `changed` says that it holds other values than the
/// recommended ones.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct More {
    pub graphics: Box<GraphicsSettings>,
    pub proton: ProtonSettings,
    pub folders: FolderSettings,
    pub updates: Box<UpdateSettings>,
    pub sources: SourceSettings,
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
    /// The switch over the lists SixStar refuses by in Advanced.
    ListsOff,
    /// The preset on Play.
    Preset,
    /// The Graphics row at this index into [`GraphicsSettings::rows`].
    Graphics(usize),
    InterfaceSize,
    StartMaximized,
    /// The Sources page's address row of this part.
    SourcePart(SourcePart),
    /// The Sources page's list-host row.
    SourceHosts,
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
    /// The interface size or the start is another than the recommended one.
    pub changed: bool,
    /// The size the settings kept for the window, at 100 % interface size; `None` while none.
    pub kept_size: Option<[u16; 2]>,
}

impl Default for WindowSettings {
    /// As designed: 100 percent, and the window at its own size.
    fn default() -> Self {
        Self {
            interface_size: RECOMMENDED_INTERFACE_SIZE,
            start_maximized: false,
            changed: false,
            kept_size: None,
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
    pub variables: Vec<VariableRow>,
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
    /// The Proton list would refuse it and the lists switch lets it be tried as it is; the
    /// picker shows `untested` behind its name.
    pub untested: bool,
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

/// One saved variable entry as the Proton page shows it, with the line that says what the next
/// start does with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VariableRow {
    /// The name it is shown and removed by: the table's row name for a known row, as the start
    /// gives it, and the typed name for a variable.
    pub name: String,
    pub value: String,
    /// The quiet line under the row: why it is left out, that SixStar sets it itself, or which
    /// file a known larp setting goes to; empty for a plain variable.
    pub line: String,
    /// Left out of the start: shown dimmed.
    pub dimmed: bool,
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

/// One kind of source on the Sources page: a part of the signed list's downloads, or its list
/// hosts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SourceKind {
    Larp,
    Proton,
    Umu,
    Runtime,
    Sdl3,
    D3dCompiler,
    Hosts,
}

impl SourceKind {
    /// The parts of the signed list a system downloads, in the Sources page's order, hosts last.
    #[must_use]
    pub fn for_platform(platform: Platform) -> &'static [Self] {
        match platform {
            Platform::Linux => &[
                Self::Larp,
                Self::Proton,
                Self::Umu,
                Self::Runtime,
                Self::Sdl3,
                Self::D3dCompiler,
                Self::Hosts,
            ],
            Platform::Windows => &[Self::Larp, Self::Sdl3, Self::D3dCompiler, Self::Hosts],
            Platform::MacOs => &[Self::Hosts],
        }
    }

    /// The part of the signed list this row adds addresses to, or `None` for the list hosts.
    #[must_use]
    pub fn part(self) -> Option<SourcePart> {
        match self {
            Self::Larp => Some(SourcePart::Larp),
            Self::Proton => Some(SourcePart::Proton),
            Self::Umu => Some(SourcePart::Umu),
            Self::Runtime => Some(SourcePart::Runtime),
            Self::Sdl3 => Some(SourcePart::Sdl3),
            Self::D3dCompiler => Some(SourcePart::D3dCompiler),
            Self::Hosts => None,
        }
    }

    /// The part of the signed list of this engine part.
    #[must_use]
    pub fn of(part: SourcePart) -> Self {
        match part {
            SourcePart::Larp => Self::Larp,
            SourcePart::Proton => Self::Proton,
            SourcePart::Umu => Self::Umu,
            SourcePart::Runtime => Self::Runtime,
            SourcePart::Sdl3 => Self::Sdl3,
            SourcePart::D3dCompiler => Self::D3dCompiler,
        }
    }
}

/// One row of the Sources page: the official addresses of a part or of the list hosts, in the
/// order they are asked, and the person's own, in the order they are tried before them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceRow {
    pub kind: SourceKind,
    /// Its name as the row says it.
    pub name: String,
    /// The person's addresses or hosts, in the order they are tried.
    pub added: Vec<String>,
    /// The official addresses or hosts the signed list names, in the order they are asked.
    pub official: Vec<String>,
}

/// The Sources page: the addresses and list hosts the person added.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceSettings {
    /// The download addresses and list hosts, one row per part this system uses and the hosts last.
    pub rows: Vec<SourceRow>,
    /// The page holds other values than the recommended ones: an address or a host.
    pub changed: bool,
    /// Why every control of the page is locked now; `None` while the page can be changed.
    pub locked: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each says one thing of its own about the page"
)]
pub struct UpdateSettings {
    /// This launcher's version.
    pub launcher: String,
    /// The official larp the next start uses on this computer's card, and the chosen Proton build;
    /// `None` where there is none.
    pub larp: Option<String>,
    /// Whoever makes the larp in use has nothing newer, as far as the last answer goes.
    pub larp_current: bool,
    pub proton: Option<String>,
    /// What the person has to know of the last check or of the list in use, a sentence a line.
    pub news: Option<String>,
    /// The hosts are being asked.
    pub checking: bool,
    /// How long ago a host last answered; `None` before that and once a later check failed.
    pub checked: Option<String>,
    /// The last check was answered and the list in use counts: what has no offer is the newest.
    pub current: bool,
    /// The installed builds whose makers offered nothing newer when they were last asked.
    pub current_builds: Vec<BuildRef>,
    pub daily: bool,
    pub changed: bool,
    /// The newer larp and Proton the person can take.
    pub offers: Vec<Offer>,
    /// What the person took and the next Play brings.
    pub taken: Vec<Offered>,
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
    /// What else to know before taking it; empty where there is nothing.
    pub notes: String,
    /// The download, in bytes.
    pub size: u64,
    /// The person took it while a game runs: it waits for the game's end.
    pub waits: bool,
    /// The download of this offer is under way: its button stops it instead of taking it.
    pub cancels: bool,
    /// Why the last press did not take it.
    pub problem: Option<String>,
}

/// A newer version of this launcher.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewLauncher {
    /// `None` once the list names no newer one and only the last failure is left to say.
    pub version: Option<String>,
    /// What the list says is new in it, why this system cannot have it, or whether it was
    /// installed; empty for none of them.
    pub news: String,
    /// How far its download is, or how it ended.
    pub line: Option<String>,
    /// The line says why it failed.
    pub failed: bool,
    pub action: LauncherAction,
    /// The button takes a click: Relaunch waits while a game runs or gets ready.
    pub enabled: bool,
}

/// What the button beside a newer launcher does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LauncherAction {
    /// There is no button: the file is there, or none can be had now.
    None,
    /// Downloads this offer, which the click names.
    Get(LauncherOffer),
    Cancel,
    /// Starts the new version, which replaced this program's own file.
    Relaunch,
}

impl Default for UpdateSettings {
    /// The first start: nothing downloaded yet, the daily check on.
    fn default() -> Self {
        Self {
            launcher: env!("CARGO_PKG_VERSION").to_owned(),
            larp: None,
            larp_current: false,
            proton: None,
            news: None,
            checking: false,
            checked: None,
            current: false,
            current_builds: Vec::new(),
            daily: true,
            changed: false,
            offers: Vec::new(),
            taken: Vec::new(),
            new_launcher: None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AdvancedSettings {
    pub sandbox_off: bool,
    /// The one switch over the variable, settings-table and Proton lists.
    pub lists_off: bool,
    pub changed: bool,
}

/// The Graphics page: larp's settings in larp's order and the section's changes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GraphicsSettings {
    pub rows: Vec<GraphicsRow>,
    /// Every value a picker can show, with its changed mark, for the width of their value column.
    pub picker_values: Vec<String>,
    /// The same for the sliders, whose values are shorter and stand right behind the track.
    pub slider_values: Vec<String>,
    pub changed: bool,
    /// The chosen preset is the person's own, by name.
    pub own: Option<String>,
    /// Single changes over the preset are open.
    pub has_changes: bool,
    /// The settings cannot be opened now: the card's actions are off.
    pub locked: bool,
    /// The form that stands in the preset card's place.
    pub form: Option<GraphicsForm>,
    /// A sentence under the preset card about the last export or import.
    pub notice: Option<GraphicsNotice>,
    /// The row to bring into view and the keyboard onto after an added setting set it, and the
    /// count of the ask so that the same row can be brought into view twice.
    pub reveal: Option<usize>,
    pub reveal_serial: u64,
    /// The ADD SETTING row of the page's own settings, while it stands there.
    pub custom_add_row: Option<usize>,
}

/// The form in the preset card's place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GraphicsForm {
    /// The name of a new set of settings.
    Save { refused: Option<String> },
    /// A new name for the own preset `from`.
    Rename {
        from: String,
        refused: Option<String>,
    },
    /// No desktop dialog opened for an export, so the path is typed for `why`.
    ExportPath { why: String },
    /// No desktop dialog opened for an import, so the path is typed for `why`.
    ImportPath { why: String },
}

/// A sentence under the preset card, in the error colour when it reports a refusal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphicsNotice {
    pub text: String,
    pub failed: bool,
}

/// One line of the Graphics page: a heading, an option, one of the person's own settings, or the
/// row that opens the form for one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphicsKind {
    Heading,
    Option,
    /// One setting of larp's that the table lacks, with its value in a box, which can be removed.
    Custom,
    /// The row that opens the form for one.
    CustomAdd,
}

/// The control an option's row shows; [`None`](GraphicsControl::None) for a row the Proton page's
/// switches own and for a line without one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphicsControl {
    None,
    Switch,
    Picker,
    Slider,
    /// A button that opens a form, as ADD SETTING does.
    Button,
}

/// One line of the Graphics page, with what it shows and reports.
#[derive(Clone, Debug, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is an independent mark of one row"
)]
pub struct GraphicsRow {
    pub kind: GraphicsKind,
    pub label: String,
    /// The group a heading belongs to, which the page jumps to; empty for every other row.
    pub group: String,
    /// What the setting does, the tip on its row's name and control; for a heading, its note.
    pub tip: String,
    /// Where the value comes from, the tip on its source glyph.
    pub source_tip: String,
    /// What a screen reader hears for the control: what it does, then its source.
    pub description: String,
    /// Why the person's change to this option cannot be used.
    pub problem: Option<String>,
    /// The option's name in the table of settings; empty for a heading or a note.
    pub name: String,
    pub control: GraphicsControl,
    /// The value in effect as the person reads it.
    pub value: String,
    /// The control's stops: larp's choices, any value in effect outside them, and `default`.
    pub choices: Vec<String>,
    /// Index into `choices`.
    pub chosen: usize,
    /// A slider's stops: larp's own numeric choices, never a value between them.
    pub stops: Vec<String>,
    /// Each stop's place along the track in thousandths, from 0 at its left end to 1000 at its
    /// right one.
    pub stop_positions: Vec<i32>,
    /// For each percent from the track's left end to its right one, the stop nearest to it: the
    /// value a click there picks.
    pub pick_table: Vec<String>,
    /// Where the current value stands along the track in thousandths, or -1 for a value that is
    /// no point of the scale (larp's default), which shows a dimmed track and no handle.
    pub handle_position: i32,
    /// The switch is on.
    pub on: bool,
    /// The values a switch gives when it is flipped on and off.
    pub on_value: String,
    pub off_value: String,
    pub changed: bool,
    /// The row holds the person's single change, which the undo button puts back to the chosen
    /// preset's value.
    pub undo: bool,
    /// The Proton page's switches decide this option: no control, a way there.
    pub proton: bool,
    /// Left out of the start, shown dimmed with `left_out` under the quiet line.
    pub dimmed: bool,
    /// Why the entry is left out, as the quiet line names it for a custom row; `None` otherwise.
    pub left_out: Option<String>,
    /// The row holds a REMOVE button that takes the entry away.
    pub remove: bool,
    pub source: Option<Source>,
    pub next_start: bool,
    /// The row the keyboard reaches before and after this one in [`GraphicsSettings::rows`], or -1.
    pub next_focus: i32,
    pub prev_focus: i32,
}

impl GraphicsSettings {
    /// The Graphics page's lines for the options `graphics` lists, for the HDR switch's value and
    /// the person's changes. `profile` comes with the key bindings and has no row here: 156
    /// options.
    #[must_use]
    pub fn from_engine(
        graphics: &crate::engine::preset::Graphics,
        hdr: bool,
        changes: &BTreeMap<String, String>,
    ) -> Self {
        let mut settings = Settings::default();
        settings.hdr = hdr;
        settings.profile_switches.clone_from(changes);
        Self::from_settings_on(graphics, &settings, Platform::THIS == Platform::Linux)
    }

    /// The Graphics page's lines for `settings`: the HDR switch, the person's changes, the lists
    /// switch and the chosen own preset, so the page and the start answer with one voice.
    #[must_use]
    pub fn from_settings(graphics: &crate::engine::preset::Graphics, settings: &Settings) -> Self {
        Self::from_settings_on(graphics, settings, Platform::THIS == Platform::Linux)
    }

    /// [`GraphicsSettings::from_engine`] as a window with or without the Proton page sees it,
    /// which owns the setting rows it decides.
    #[cfg(test)]
    fn from_engine_on(
        graphics: &crate::engine::preset::Graphics,
        hdr: bool,
        changes: &BTreeMap<String, String>,
        proton_page: bool,
    ) -> Self {
        let mut settings = Settings::default();
        settings.hdr = hdr;
        settings.profile_switches.clone_from(changes);
        Self::from_settings_on(graphics, &settings, proton_page)
    }

    /// [`GraphicsSettings::from_settings`] for a window with or without the Proton page, which
    /// owns the setting rows it decides.
    fn from_settings_on(
        graphics: &crate::engine::preset::Graphics,
        settings: &Settings,
        proton_page: bool,
    ) -> Self {
        let hdr = settings.hdr;
        let changes = &settings.profile_switches;
        let mut rows: Vec<GraphicsRow> = Vec::new();
        let mut previous: Option<Heading> = None;
        let mut names: BTreeSet<&str> = BTreeSet::new();
        for row in &graphics.rows {
            // `profile` comes with the key bindings: the page has no row for it.
            if row.name == "profile" {
                continue;
            }
            let heading = row.option.heading;
            if previous != Some(heading) {
                let mut title = heading_row(heading.group(), heading_label(heading));
                if is_untested(heading) {
                    words::UNTESTED_BY_LARP.clone_into(&mut title.tip);
                }
                rows.push(title);
                previous = Some(heading);
            }
            names.insert(row.name);
            rows.push(option_row(
                row,
                hdr,
                &graphics.launch.unusable,
                proton_page,
                graphics.build.as_ref(),
            ));
        }
        let own_origin = graphics.launch.origin == PresetOrigin::Own;
        let own_preset = settings.profile.own_name().and_then(|name| {
            settings
                .own_presets
                .iter()
                .find(|preset| preset.name == name)
        });
        for change in &graphics.launch.unusable {
            if names.contains(change.name.as_str())
                || change.name == "profile"
                || split_custom(&change.name).is_some()
            {
                continue;
            }
            let mut extra = text_row(GraphicsKind::Option, change.name.clone());
            let from_person = changes.contains_key(&change.name);
            let source = if from_person || !own_origin {
                Source::Person
            } else {
                Source::Own
            };
            super::about::option(&change.name).clone_into(&mut extra.tip);
            extra.source_tip = words::source(source, None);
            extra.description = words::setting_tip(&change.name, source, None);
            extra.problem = Some(words::unusable_change(&change.name));
            extra.name.clone_from(&change.name);
            extra.value = changes.get(&change.name).cloned().unwrap_or_default();
            extra.changed = true;
            extra.undo = from_person;
            extra.source = Some(source);
            rows.push(extra);
        }
        // The person's own settings of larp's that the table lacks: one row each, the person's
        // single changes first and the chosen own preset's under them.
        let mut custom_names: BTreeSet<String> = BTreeSet::new();
        for name in changes.keys() {
            if split_custom(name).is_some() {
                custom_names.insert(name.clone());
            }
        }
        if let Some(preset) = own_preset {
            for name in preset.settings.keys() {
                if split_custom(name).is_some() && !changes.contains_key(name) {
                    custom_names.insert(name.clone());
                }
            }
        }
        if settings.lists_off || !custom_names.is_empty() {
            rows.push(heading_row(
                words::OWN_SETTINGS,
                words::OWN_SETTINGS.to_uppercase(),
            ));
            for name in &custom_names {
                let Some((section, key)) = split_custom(name) else {
                    continue;
                };
                let from_person = changes.contains_key(name);
                let source = if from_person {
                    Source::Person
                } else {
                    Source::Own
                };
                let value = changes
                    .get(name)
                    .or_else(|| {
                        let preset = own_preset?;
                        preset.settings.get(name)
                    })
                    .cloned()
                    .unwrap_or_default();
                let left_out = graphics
                    .launch
                    .unusable
                    .iter()
                    .find(|change| change.name == *name)
                    .map(|change| {
                        format!(
                            "{}{}",
                            words::LEFT_OUT,
                            words::setting_left_out(&change.why)
                        )
                    });
                let mut row = text_row(GraphicsKind::Custom, key.to_owned());
                row.tip = words::custom_setting_file(section);
                row.source_tip = words::source(source, None);
                row.name.clone_from(name);
                row.value = value;
                row.dimmed = left_out.is_some();
                row.left_out = left_out;
                row.remove = true;
                row.changed = from_person;
                row.source = Some(source);
                rows.push(row);
            }
            let mut add = text_row(GraphicsKind::CustomAdd, words::OTHER_SETTING.to_owned());
            words::OTHER_SETTING_TIP.clone_into(&mut add.tip);
            add.control = GraphicsControl::Button;
            "add-setting".clone_into(&mut add.name);
            rows.push(add);
        }
        let focusable: Vec<usize> = rows
            .iter()
            .enumerate()
            .filter(|(_, row)| match row.kind {
                GraphicsKind::Option => {
                    !row.dimmed && (row.control != GraphicsControl::None || row.proton || row.undo)
                }
                GraphicsKind::Custom | GraphicsKind::CustomAdd => true,
                GraphicsKind::Heading => false,
            })
            .map(|(index, _)| index)
            .collect();
        for (at, &index) in focusable.iter().enumerate() {
            rows[index].prev_focus = at
                .checked_sub(1)
                .and_then(|before| focusable.get(before))
                .map_or(-1, |&row| i32::try_from(row).unwrap_or(-1));
            rows[index].next_focus = focusable
                .get(at + 1)
                .map_or(-1, |&row| i32::try_from(row).unwrap_or(-1));
        }
        let custom_add_row = rows
            .iter()
            .position(|row| row.kind == GraphicsKind::CustomAdd);
        Self {
            picker_values: column_values(&rows, GraphicsControl::Picker),
            slider_values: column_values(&rows, GraphicsControl::Slider),
            rows,
            changed: false,
            own: None,
            has_changes: !changes.is_empty(),
            locked: false,
            form: None,
            notice: None,
            reveal: None,
            reveal_serial: 0,
            custom_add_row,
        }
    }
}

/// Every value the rows with this control can show, each once.
fn column_values(rows: &[GraphicsRow], control: GraphicsControl) -> Vec<String> {
    let values: BTreeSet<String> = rows
        .iter()
        .filter(|row| row.control == control)
        .flat_map(|row| {
            row.choices
                .iter()
                .map(|choice| display_value(choice))
                .chain([row.value.clone()])
        })
        .collect();
    values.into_iter().collect()
}

fn heading_row(group: &str, label: String) -> GraphicsRow {
    let mut row = text_row(GraphicsKind::Heading, label);
    group.clone_into(&mut row.group);
    row
}

fn text_row(kind: GraphicsKind, label: String) -> GraphicsRow {
    GraphicsRow {
        kind,
        label,
        group: String::new(),
        tip: String::new(),
        source_tip: String::new(),
        description: String::new(),
        problem: None,
        name: String::new(),
        control: GraphicsControl::None,
        value: String::new(),
        choices: Vec::new(),
        chosen: 0,
        stops: Vec::new(),
        stop_positions: Vec::new(),
        pick_table: Vec::new(),
        handle_position: -1,
        on: false,
        on_value: String::new(),
        off_value: String::new(),
        changed: false,
        undo: false,
        proton: false,
        dimmed: false,
        left_out: None,
        remove: false,
        source: None,
        next_start: false,
        next_focus: -1,
        prev_focus: -1,
    }
}

fn option_row(
    row: &crate::engine::preset::Row,
    hdr: bool,
    unusable: &[crate::engine::preset::Unusable],
    proton_page: bool,
    build: Option<&(String, crate::engine::list::Rules)>,
) -> GraphicsRow {
    let next_start = row.option.next_start;
    let (raw, display, source, changed, beside) = if row.switch_decided {
        if proton_page {
            let raw = if hdr { "on" } else { "off" };
            (raw.to_owned(), raw.to_owned(), Source::Proton, false, None)
        } else {
            // No Proton page here: the option is larp's own menu's to set, and its value is not
            // the Proton page's switch (which no window sets here).
            (String::new(), String::new(), Source::LarpMenu, false, None)
        }
    } else {
        match &row.value {
            crate::engine::preset::RowValue::Preset(preset) => (
                preset.value.clone(),
                display_value(&preset.value),
                source_of(preset.source),
                false,
                None,
            ),
            crate::engine::preset::RowValue::Person { value, preset } => (
                value.clone(),
                display_value(value),
                Source::Person,
                true,
                preset.as_ref().map(|preset| display_value(&preset.value)),
            ),
            crate::engine::preset::RowValue::Own { value } => (
                value.clone(),
                display_value(value),
                Source::Sixstar,
                false,
                None,
            ),
            crate::engine::preset::RowValue::Default => {
                let raw = default_raw(row.option);
                (
                    raw.to_owned(),
                    display_value(raw),
                    Source::Default,
                    false,
                    None,
                )
            }
        }
    };
    let control = if row.switch_decided {
        GraphicsControl::None
    } else {
        match row.control {
            SettingControl::Switch => GraphicsControl::Switch,
            SettingControl::Picker => GraphicsControl::Picker,
            SettingControl::Slider => GraphicsControl::Slider,
        }
    };
    let chosen = row
        .choices
        .iter()
        .position(|choice| choice == &raw)
        .unwrap_or(0);
    let (stops, stop_positions, pick_table, handle_position) = slider_geometry(row, control, &raw);
    let switch = control == GraphicsControl::Switch;
    let on = switch && (raw == "on" || raw == "1");
    let (on_value, off_value) = if switch {
        let on_token = if row.choices.iter().any(|choice| choice == "on") {
            "on"
        } else {
            "1"
        };
        let off_token = if row.choices.iter().any(|choice| choice == "off") {
            "off"
        } else {
            "0"
        };
        (on_token.to_owned(), off_token.to_owned())
    } else {
        (String::new(), String::new())
    };
    let problem = if row.switch_decided {
        None
    } else {
        unusable
            .iter()
            .find(|change| change.name == row.name)
            .map(|_| words::unusable_change(row_label(row.option)))
    };
    let allowed = crate::engine::list::ALLOWED
        .iter()
        .find(|allowed| allowed.name == row.name);
    let unused =
        build.is_some_and(|(_, rules)| allowed.is_some_and(|allowed| rules.unused(allowed)));
    let said = match (build, allowed) {
        (Some((name, _)), _) if unused => Some(words::build_does_not_use(name)),
        (Some((name, rules)), Some(allowed)) => rules.swap(allowed.name, &raw).map(|to| match to {
            Some(value) => words::build_uses(name, &display_value(value)),
            None => words::build_uses_default(name),
        }),
        _ => None,
    };
    let base = super::about::option(row.option.key);
    let source_words = words::source(source, beside.as_deref());
    let (tip, description) = match &said {
        None => (
            base.to_owned(),
            words::setting_tip(row.option.key, source, beside.as_deref()),
        ),
        Some(said) => {
            let tip = said.clone();
            let description = if base.is_empty() && source == Source::Default {
                tip.clone()
            } else {
                format!("{tip} {source_words}")
            };
            (tip, description)
        }
    };
    let changed = changed && !unused;
    GraphicsRow {
        kind: GraphicsKind::Option,
        label: row_label(row.option).to_owned(),
        group: String::new(),
        tip,
        source_tip: match source {
            Source::Default => String::new(),
            _ => source_words,
        },
        description,
        problem,
        name: row.name.to_owned(),
        control,
        value: display,
        choices: row.choices.clone(),
        chosen,
        stops,
        stop_positions,
        pick_table,
        handle_position,
        on,
        on_value,
        off_value,
        changed,
        undo: changed,
        proton: row.switch_decided && proton_page,
        dimmed: unused,
        left_out: None,
        remove: false,
        source: Some(source),
        next_start,
        next_focus: -1,
        prev_focus: -1,
    }
}

/// larp's label of an option, shorter where the row must stand on one line in the smallest window.
fn row_label(option: &F10) -> &str {
    match option.key {
        "vehicle_auto_center" => "Auto-center when driving",
        _ => option.label,
    }
}

fn heading_label(heading: Heading) -> String {
    match heading.section() {
        Some(section) => format!(
            "{} - {}",
            heading.group().to_uppercase(),
            section.to_uppercase()
        ),
        None => heading.group().to_uppercase(),
    }
}

fn is_untested(heading: Heading) -> bool {
    matches!(
        heading,
        Heading::Quality | Heading::Shadows | Heading::Textures | Heading::WaterAndVolumetrics
    )
}

fn source_of(source: PresetSource) -> Source {
    match source {
        PresetSource::Larp => Source::Larp,
        PresetSource::Measured => Source::Measured,
        PresetSource::Own => Source::Own,
    }
}

fn default_raw(option: &F10) -> &'static str {
    match option.default {
        DefaultValue::Choice(value) => value,
        DefaultValue::Own(_) | DefaultValue::Dynamic | DefaultValue::FollowsProfile => "default",
    }
}

/// Where a slider's stops and its current value stand along its track, in thousandths from the
/// track's left end: larp's numeric choices in order, the stop nearest to each percent of the
/// track, and the value's own place, or -1 where the value is no point of the scale (larp's
/// default) and shows no handle. A numeric value outside larp's stops extends the scale to
/// cover it, so the handle stands at the place its number gives it.
fn slider_geometry(
    row: &crate::engine::preset::Row,
    control: GraphicsControl,
    raw: &str,
) -> (Vec<String>, Vec<i32>, Vec<String>, i32) {
    if control != GraphicsControl::Slider {
        return (Vec::new(), Vec::new(), Vec::new(), -1);
    }
    let stops: Vec<(String, f64)> = row
        .option
        .choices
        .iter()
        .filter_map(|choice| number(choice).map(|n| ((*choice).to_owned(), n)))
        .collect();
    let Some(first) = stops.first() else {
        return (Vec::new(), Vec::new(), Vec::new(), -1);
    };
    let value = number(raw);
    let mut lo = first.1;
    let mut hi = first.1;
    for &(_, n) in &stops {
        lo = lo.min(n);
        hi = hi.max(n);
    }
    if let Some(value) = value {
        lo = lo.min(value);
        hi = hi.max(value);
    }
    let place = |n: f64| -> i32 {
        if hi > lo {
            (((n - lo) / (hi - lo)) * 1000.0).round() as i32
        } else {
            0
        }
    };
    let names: Vec<String> = stops.iter().map(|(name, _)| name.clone()).collect();
    let positions: Vec<i32> = stops.iter().map(|&(_, n)| place(n)).collect();
    let handle = value.map_or(-1, place);
    // One entry for each percent of the track: the stop nearest to that place. The slider reads
    // them from `share * 100.0`.
    let table = (0..=100)
        .map(|percent| {
            let share = percent * 10;
            let mut best = 0;
            let mut closest = i32::MAX;
            for (index, &position) in positions.iter().enumerate() {
                let distance = (position - share).abs();
                if distance < closest {
                    closest = distance;
                    best = index;
                }
            }
            names[best].clone()
        })
        .collect();
    (names, positions, table, handle)
}

fn number(value: &str) -> Option<f64> {
    let value = value.trim_end_matches('%');
    let value = value.strip_prefix('+').unwrap_or(value);
    value.parse().ok()
}

/// The value as the person reads it: larp's own default marker is the word "Default".
fn display_value(raw: &str) -> String {
    if raw == "default" {
        words::graphics_default_value().to_owned()
    } else {
        raw.to_owned()
    }
}

/// Who says that a setting's value is right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// larp's own recommendation.
    Larp,
    /// Measured by the launcher's makers.
    Measured,
    /// Changed by the person.
    Person,
    /// Saved in a preset of the person's own.
    Own,
    /// SixStar's own default: what the start gives larp unless a preset or the person changes it.
    Sixstar,
    /// Neither the preset nor the person sets it: larp's own default.
    Default,
    /// The Proton page's switches decide this option.
    Proton,
    /// Left to larp's own menu: the option the Proton page's switches would own, where there is
    /// no Proton page.
    LarpMenu,
}

/// How the newest run went, as larp's log told it, without generated frames.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LastGame {
    /// Frames a second, on average and at the lowest.
    pub average: u32,
    pub lowest: u32,
    /// The most video memory it used, as the person reads it.
    pub video_memory: Option<String>,
}

impl LastGame {
    /// The figures of `run`; `None` for one that never reached its world.
    pub(crate) fn of(run: &history::Run) -> Option<Self> {
        Some(Self {
            average: run.average?.round() as u32,
            lowest: run.lowest?.round() as u32,
            video_memory: run
                .video_memory
                .map(|mebibytes| words::amount(mebibytes.saturating_mul(1 << 20))),
        })
    }
}

/// Play's first figure: all play time and the newest run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlayTime {
    /// All play time in seconds.
    pub total: u64,
    /// The newest run's end; its start where an older record says nothing of its end.
    pub last: SystemTime,
}

/// One game played, as the Logs page lists it: its log, its record, or both.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Game {
    /// When it was played: the run's end, or its log's time for a game known by its log alone;
    /// an older record without an end counts from its start.
    pub started: SystemTime,
    /// How it ended, as its record kept it; `None` for a game known by its log alone.
    pub ending: Option<history::Ending>,
    /// The build's name and version, as its record kept them; empty without a record.
    pub build: String,
    pub version: String,
    pub preset: Option<String>,
    /// How long the game ran, in seconds; `None` without a record.
    pub length: Option<u64>,
    /// Average frames a second as its column shows it: "60"; `None` without figures.
    pub average: Option<String>,
    /// Lowest frames a second as its column shows it: "52"; `None` without figures.
    pub lowest: Option<String>,
    /// Video memory as its column shows it: "9.4 GB"; `None` when larp's log gave none.
    pub video_memory: Option<String>,
    /// Its run log is still kept in the data folder.
    pub has_log: bool,
    /// Its record is kept, so its report can be shown.
    pub recorded: bool,
}

/// One group of sessions of one build and one preset, as the comparison lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub build: String,
    pub version: String,
    pub preset: Option<String>,
    pub count: usize,
    /// The lowest and the highest average of the group, in frames a second: "48", "61".
    pub lowest: String,
    pub highest: String,
    /// One sentence for each other group this one may be set against, in group order.
    pub lines: Vec<String>,
}

/// The report of the chosen game.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub state: ReportState,
}

/// What the report of the chosen game stands at.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ReportState {
    #[default]
    None,
    Reading,
    Ready(Box<ReportView>),
    Unreadable,
}

/// A report: its text for the view and the clipboard, and how its last save went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReportView {
    /// The whole report, for the clipboard.
    pub text: Arc<str>,
    /// The report's lines, as the view shows them, only the ones in view asked for.
    pub lines: LogLines,
    /// The run's own log is still kept.
    pub log_kept: bool,
    /// The copy that waits to go on the clipboard once.
    pub copied: Option<CopiedReport>,
    /// The report is being saved.
    pub saving: bool,
    /// Where the last save put it, or why it could not be saved.
    pub note: Option<ReportNote>,
}

/// What the last save of a report left: its file, or why it is not there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReportNote {
    pub text: String,
    pub failed: bool,
}

/// Every game played, and the box under the list that shows the chosen one's log or report.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Logs {
    /// One row for every game played, newest first: a log, a record or both, joined.
    pub games: Vec<Game>,
    /// Index into `games` of the chosen game.
    pub chosen: usize,
    /// The chosen game's log while LOG shows.
    pub text: LogText,
    /// The box shows the chosen game's report, not its log.
    pub showing_report: bool,
    /// The comparison's groups, in the record's order.
    pub groups: Vec<Group>,
    /// The comparison is shown in place of the list and the box.
    pub comparing: bool,
    /// The chosen game's report, and its last copy or save.
    pub report: Report,
    /// No desktop dialog opened to save the report in, so the path is typed for this reason.
    pub typing_report: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum LogText {
    /// No game is chosen.
    #[default]
    None,
    Reading,
    Read(LogLines),
    /// The chosen game's log is no longer kept.
    Gone,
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
    text: Arc<str>,
    /// The byte where each line starts, and one past the end.
    starts: Box<[usize]>,
}

impl LogLines {
    /// Splits `text` at its line ends. A last line without one counts as a line too.
    #[must_use]
    pub fn new(text: String) -> Self {
        Self::shared(Arc::from(text))
    }

    /// As [`LogLines::new`], over a text another copy shares: a report's text is held for the
    /// view, the clipboard and its lines at once.
    #[must_use]
    pub fn shared(text: Arc<str>) -> Self {
        let mut starts: Vec<usize> = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(at, _)| at + 1))
            .collect();
        if starts.last() != Some(&text.len()) {
            starts.push(text.len());
        }
        Self(Arc::new(Lines {
            text,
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
        /// The playable path the slot held before, which stays what Play uses.
        kept: Option<PathBuf>,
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
            Self::Refused { kept, .. } => kept.as_deref(),
            Self::Empty
            | Self::NotFound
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
    /// How much of the whole work is done, in thousandths. It never goes back, and is under
    /// [`ALL_DONE`](Self::ALL_DONE) while anything is left.
    pub share: u16,
    /// Where something is downloaded, how long it takes until the game shows: the downloads and
    /// the shaders after them, in one sentence.
    pub left: Option<String>,
    /// Every part of the work, in its order.
    pub steps: Vec<Step>,
}

impl Getting {
    /// The share of work that is over.
    pub const ALL_DONE: u16 = 1000;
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
    /// When the game's process started, from which the window counts how long it runs.
    pub since: Option<SystemTime>,
    /// One sentence each, under Play's bar, for as long as it holds.
    pub lines: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// The process started, and larp has said nothing yet.
    Starting,
    /// larp prepares shaders: how many are left, and how many there are where larp says so. On a
    /// first start it does not.
    Shaders { left: u64, all: Option<u64> },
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
    /// Which of `profiles` the person saved themselves, in the same order.
    pub own: Vec<bool>,
    /// Index into `profiles`; one past the end stands for the last.
    pub chosen: usize,
    pub reason: Reason,
    /// The profile SixStar recommends for the card it found, whichever one is chosen.
    pub recommended: Option<Recommended>,
    /// The chosen profile's own line, under its name.
    pub line: Option<String>,
    /// The lines of all the list's profiles: the tallest one decides the room for `line`.
    pub lines: Vec<String>,
    /// The warning that the card has less video memory than the profile needs.
    pub short: Option<String>,
    /// The frames measured for the profile, with the card they were measured on.
    pub frames: Option<String>,
    /// What the computer lacks for busy scenes, and a chosen profile that is gone.
    pub advice: Vec<String>,
}

/// The profile SixStar recommends, and the card it is recommended for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recommended {
    /// Index into [`Picture::profiles`].
    pub profile: usize,
    pub card: String,
    pub memory_gb: u32,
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
    /// The ADD BUILD button of the Builds page: opens the box for a repository link.
    OpenAddBuild,
    /// The cross or Escape of that box: closes it and forgets its link.
    CloseAddBuild,
    /// The ADD button or Enter of that box, with the field's text.
    AddOwnBuild(String),
    /// The answer to the question before an own build is added: `true` for ADD, `false` for
    /// CANCEL, which returns to the box with its link.
    AnswerAddBuild(bool),
    /// A press on a file row of the own build `build`: picks that archive and downloads nothing.
    PickOwnFile(BuildRef, String),
    /// The OTHER FILE button of the own build `build`: shows its file rows again.
    OtherOwnFile(BuildRef),
    /// A press on a program row of the own build `build`: picks that program below the release
    /// root and completes its install.
    PickOwnProgram(BuildRef, String),
    /// The person answered the add question with ADD for the installed own build `build`: keeps
    /// its yes and chooses it, with the consent its card showed.
    ConfirmOwnBuild(BuildRef, String),
    /// Adds an address to the download addresses of this part.
    AddSourceAddress(SourcePart, String),
    /// Removes `address` from the download addresses of this part.
    RemoveSourceAddress(SourcePart, String),
    /// Adds a list host the update check asks before the list's own.
    AddSourceHost(String),
    /// Removes the list host `host`.
    RemoveSourceHost(String),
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
    /// Downloads the newer launcher that the pressed button was drawn for.
    GetLauncher(LauncherOffer),
    CancelLauncher,
    /// Starts the new launcher that replaced this program's own file, and closes this window.
    Relaunch,
    /// Sets the option `name` of the table of settings to `value`, as the person's single change.
    SetGraphics(String, String),
    /// Removes the person's single change to the Graphics option `name`, so its row holds the
    /// chosen preset's value again and every other row stays as it is.
    UndoGraphics(String),
    /// Adds a setting of larp's that the table lacks, under the file of the form, with its name
    /// and value.
    AddCustomSetting(SettingFile, String, String),
    /// Removes the person's custom setting `name` from the page and the start.
    RemoveCustomSetting(String),
    /// Opens the form that saves the current settings as an own preset.
    OpenSavePreset,
    /// Opens the form that renames the chosen own preset.
    OpenRenamePreset,
    /// The person typed in the preset name field.
    PresetNameEdited,
    /// The form's SAVE or Enter: a new preset's name, or its new name when renaming.
    SubmitPreset(String),
    /// The form's CANCEL or Escape.
    ClosePresetForm,
    /// Saves the current settings into the chosen own preset.
    UpdatePreset,
    /// Deletes the own preset named, after the person confirmed it.
    DeletePreset(String),
    /// Opens the desktop's save dialog for an export.
    Export,
    /// Opens the desktop's file chooser for an import.
    Import,
    /// A path typed for an export where no desktop dialog opened.
    ExportPath(String),
    /// A path typed for an import where no desktop dialog opened.
    ImportPath(String),
    /// Stops asking about settings changed in the game until the next game or opening.
    DismissChanges,
    /// Keeps the values larp's settings files hold as the person's changes.
    KeepChanges,
    /// Writes SixStar's values back over the values larp's settings files hold.
    RestoreChanges,
    /// `true` only after the person confirmed it.
    SandboxOff(bool),
    /// The switch over the lists SixStar refuses by, in Advanced: `true` only after the question.
    ListsOff(bool),
    /// Index into [`INTERFACE_SIZES`].
    InterfaceSize(usize),
    StartMaximized(bool),
    /// Index into [`Logs::games`]: chooses that game, showing its log, or its report when its log
    /// is no longer kept.
    PickGame(usize),
    /// LOG: the box shows the chosen game's log.
    ShowLog,
    /// REPORT: the box shows the chosen game's report.
    ShowReport,
    /// COMPARE: the groups take the place of the list and the box, or the list comes back.
    ToggleCompare,
    /// SAVE of the report: the desktop's save dialog chooses where its ZIP goes.
    SaveReport,
    /// A path typed for the report where no desktop dialog opened.
    ReportPath(String),
    /// The box for that path closes without one.
    StopReportPath,
    /// The answer to the [`ReplaceQuestion`] of this number: `true` replaces the file.
    AnswerReplace(i32, bool),
    /// The person pressed CLEAR on the Storage page and confirmed the question.
    ClearStorage(StorageClear),
    /// Opens the folder of this part of the data folder.
    OpenStorage(StorageKind),
    /// The person pressed Add to Steam.
    AddToSteam,
    /// The build Play starts from now on.
    ChooseBuild(BuildRef),
    /// The build to install or update, with the consent its card showed: `true` only after the
    /// person answered the warning that SixStar does not check the build with install.
    InstallBuild(BuildRef, String, bool),
    /// The build the person agreed to try after the question about one that is not for this
    /// computer, with the consent its card showed.
    TryBuild(BuildRef, String),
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
    /// The person pressed "Request a build" on the Builds page.
    RequestBuild,
    /// What the person asked of the offer, the list, the copy or the result.
    MoveIn(MoveInAction),
}

/// One of larp's files the Graphics page's form picks for a custom setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingFile {
    Picture,
    Untested,
    Menu,
    Controls,
}

impl SettingFile {
    /// In the order the picker shows them.
    pub const ALL: [Self; 4] = [Self::Picture, Self::Untested, Self::Menu, Self::Controls];

    /// The part of larp's files this file names.
    pub(crate) fn destination(self) -> Destination {
        match self {
            Self::Picture => Destination::Picture,
            Self::Untested => Destination::Untested,
            Self::Menu => Destination::MenuStyle,
            Self::Controls => Destination::Controls,
        }
    }

    /// The file of index `index` of [`Self::ALL`].
    pub(crate) fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }
}

/// What the person chooses in the system's own window to choose in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    /// The game folder or the game exe.
    Slot(Which),
    DataFolder,
    /// A folder the game may reach beside its own.
    ExtraFolder,
    ModFile,
    ModFolder,
    /// The desktop's save dialog for larp's settings export.
    ExportSave,
    /// The desktop's save dialog for a run's report ZIP.
    ReportSave,
    /// The desktop's file chooser for a larp settings file to import.
    SettingsFile,
    /// The desktop's save dialog for a save set export, with the suggested file name.
    SaveSet {
        name: String,
    },
    /// The desktop's file chooser for a save set archive to import.
    SaveArchive,
    /// The desktop's folder chooser for a save set folder to import.
    SaveFolder,
    /// The desktop's folder chooser for the move-in list's "Choose a folder".
    MoveInFolder,
}

impl Choice {
    /// The file filter its chooser offers first: a name for the dropdown, and the extension its
    /// files end in, in any case. `None` for a folder chooser, whose window lists folders alone.
    #[must_use]
    pub fn file_filter(&self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Slot(Which::Exe) => Some(("Programs", "exe")),
            Self::ModFile | Self::ReportSave | Self::SaveSet { .. } | Self::SaveArchive => {
                Some(("Archives", "zip"))
            }
            Self::ExportSave | Self::SettingsFile => Some(("Settings", "ini")),
            _ => None,
        }
    }

    /// The kinds Windows' file dialog offers first: a name for its dropdown and the extensions
    /// its files end in, in any case. `None` for a folder chooser, whose dialog lists folders
    /// alone.
    #[must_use]
    pub fn file_filters(&self) -> Option<(&'static str, &'static [&'static str])> {
        match self {
            Self::Slot(Which::Exe) => Some(("Programs", &["exe"])),
            Self::ModFile => Some(("Mods", &["dll", "asi"])),
            Self::ReportSave | Self::SaveSet { .. } | Self::SaveArchive => {
                Some(("Archives", &["zip"]))
            }
            Self::ExportSave | Self::SettingsFile => Some(("Settings", &["ini"])),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::preset::{Graphics, Launch, Row, RowValue};

    fn hdr_graphics() -> Graphics {
        let allowed = crate::engine::list::ALLOWED
            .iter()
            .find(|allowed| allowed.name == "LARP_HDR")
            .expect("the HDR row");
        let option = allowed.f10.as_ref().expect("an F10 option");
        Graphics {
            rows: vec![Row {
                name: allowed.name,
                option,
                control: option.control(),
                choices: option
                    .choices
                    .iter()
                    .map(|choice| (*choice).to_owned())
                    .collect(),
                value: RowValue::Default,
                switch_decided: true,
            }],
            launch: Launch::new(
                crate::engine::list::Overrides::strict(),
                None,
                &crate::engine::preset::Computer::default(),
                &BTreeMap::new(),
            ),
            build: None,
        }
    }

    /// R2 G3: the HDR row links the Proton page only where there is one; without it the row
    /// stands with no link and no sentence about that page.
    #[test]
    fn the_hdr_row_links_the_proton_page_only_where_there_is_one() {
        let graphics = hdr_graphics();
        let with = GraphicsSettings::from_engine_on(&graphics, true, &BTreeMap::new(), true);
        let row = with
            .rows
            .iter()
            .find(|row| row.kind == GraphicsKind::Option)
            .expect("the row");
        assert!(row.proton);
        assert_eq!(row.source, Some(Source::Proton));
        assert_eq!(row.value, "on");
        assert!(row.description.contains("Proton"), "{}", row.description);

        let without = GraphicsSettings::from_engine_on(&graphics, false, &BTreeMap::new(), false);
        let row = without
            .rows
            .iter()
            .find(|row| row.kind == GraphicsKind::Option)
            .expect("the row");
        assert!(!row.proton, "no link to a page that is not there");
        assert_eq!(row.control, GraphicsControl::None);
        assert_eq!(row.source, Some(Source::LarpMenu));
        assert_eq!(row.value, "");
        assert!(!row.description.contains("Proton"), "{}", row.description);
    }

    /// graphics.md: the undo button marks a person's single change to an offered option; a
    /// Proton page row, an unusable change, and an own preset's unusable setting never get it,
    /// while a person's unusable setting of a name the table does not know does.
    #[test]
    fn undo_marks_only_the_persons_single_changes() {
        let changes = BTreeMap::from([
            ("stretch".to_owned(), "1".to_owned()),
            ("LARP_RESOLUTION".to_owned(), "1x1".to_owned()),
            ("LARP_GONE".to_owned(), "1".to_owned()),
            ("LARP_HDR".to_owned(), "on".to_owned()),
        ]);
        let built = crate::engine::preset::graphics(
            crate::engine::list::Overrides::strict(),
            None,
            &crate::engine::preset::Computer::default(),
            &changes,
            &[],
        );
        let settings = GraphicsSettings::from_engine_on(&built, true, &changes, true);
        let row = |name: &str| {
            settings
                .rows
                .iter()
                .find(|row| row.kind == GraphicsKind::Option && row.name == name)
                .unwrap_or_else(|| panic!("no row {name}"))
        };
        let stretch = row("stretch");
        assert!(stretch.changed);
        assert!(stretch.undo, "the person's own change");
        let resolution = row("LARP_RESOLUTION");
        assert!(!resolution.changed);
        assert!(!resolution.undo, "a change the table cannot use");
        assert!(resolution.problem.is_some());
        let hdr = row("LARP_HDR");
        assert!(hdr.proton);
        assert!(!hdr.changed);
        assert!(!hdr.undo, "the Proton page's row");
        let gone = row("LARP_GONE");
        assert_eq!(gone.source, Some(Source::Person));
        assert!(gone.undo, "the person's change of a name the table lacks");
        assert_eq!(gone.control, GraphicsControl::None);

        let own = crate::engine::state::OwnPreset::new(
            "Mine".to_owned(),
            BTreeMap::from([("future".to_owned(), "1".to_owned())]),
        );
        let built = crate::engine::preset::graphics(
            crate::engine::list::Overrides::strict(),
            Some(crate::engine::preset::PresetRef::Own(&own)),
            &crate::engine::preset::Computer::default(),
            &BTreeMap::new(),
            &[],
        );
        let settings = GraphicsSettings::from_engine_on(&built, true, &BTreeMap::new(), true);
        let future = settings
            .rows
            .iter()
            .find(|row| row.kind == GraphicsKind::Option && row.name == "future")
            .expect("the own preset's unusable setting");
        assert_eq!(future.source, Some(Source::Own));
        assert!(
            !future.undo,
            "an own preset's setting, not the person's change"
        );

        // With the lists switch on, a value the table would refuse on an offered row is the
        // person's single change too, so its row shows the undo button.
        let mut open = crate::engine::state::Settings::default();
        open.lists_off = true;
        let out = BTreeMap::from([("LARP_RESOLUTION".to_owned(), "1x1".to_owned())]);
        let built = crate::engine::preset::graphics(
            crate::engine::list::Overrides::of(&open),
            None,
            &crate::engine::preset::Computer::default(),
            &out,
            &[],
        );
        let settings = GraphicsSettings::from_engine_on(&built, true, &out, true);
        let resolution = settings
            .rows
            .iter()
            .find(|row| row.name == "LARP_RESOLUTION")
            .expect("the resolution row");
        assert!(resolution.changed);
        assert!(resolution.undo);
    }
}
