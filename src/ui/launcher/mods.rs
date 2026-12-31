//! The chooser, its inspection and its warning are one request. Neither a directory name nor
//! returning to this page can make an answer to a discarded request current again.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::thread;

use crate::engine::fetch::{self, Cancel};
use crate::engine::launch;
use crate::engine::list::{Helper, List, Mod, Reason};
use crate::engine::mods::{self, Error, Installed, ListedKey, Selection, Store};
#[cfg(windows)]
use crate::engine::setup;
use crate::engine::state::{DataFolder, State};
use crate::ui::PortalError;
use crate::ui::screen::{BuildWork, Choice, ModAction, ModCard, ModTyping, ModWarning, Mods, Page};
use crate::ui::words;

use super::{Kind, Message, Worker, deliver, progress_shown};

#[derive(Default)]
pub(super) struct Library {
    folder: Option<PathBuf>,
    store: Store,
    unreadable: Option<String>,
    revision: u64,
    selection: Option<Request>,
    last_request: i32,
    work: Option<Work>,
    problems: HashMap<ProblemKey, String>,
    problem: Option<String>,
    /// The listed mod whose INSTALL waits on the question before the first install on Windows.
    pub(super) consent: Option<String>,
    /// The mods larp loads of its own from `%LOCALAPPDATA%\larp\mods`, read when the page opens
    /// and after a game.
    other: Option<OtherFolder>,
    /// Where the other folder's `%LOCALAPPDATA%` lies in a test, in the place of the system's.
    #[cfg(test)]
    pub(super) other_door: Option<PathBuf>,
    #[cfg(test)]
    pub(super) server: Option<std::net::SocketAddr>,
}

/// Where larp loads mods of its own from, and how many `.dll` and `.asi` files lie directly in
/// it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct OtherFolder {
    pub(super) folder: PathBuf,
    pub(super) count: usize,
}

struct Request {
    number: i32,
    step: Step,
}

enum Step {
    Choosing,
    Inspecting(Cancel),
    Warning(Selection),
    Failed(String),
    /// The chooser did not open: the box to type the path stands in its place, with the reason.
    Typing {
        choice: Choice,
        why: String,
    },
}

struct Work {
    key: String,
    listed: Option<ListedKey>,
    cancel: Cancel,
    label: String,
    progress: Option<u8>,
    downloading: bool,
    thread: thread::JoinHandle<()>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum ProblemKey {
    Action(String),
    Listed(ListedKey),
}

fn problem_key(listed: Option<&ListedKey>, key: &str) -> Option<ProblemKey> {
    match listed {
        Some(id) => Some(ProblemKey::Listed(id.clone())),
        None if key.is_empty() => None,
        None => Some(ProblemKey::Action(key.to_owned())),
    }
}

pub(super) enum Reply {
    /// The inspected selection, or the sentence a person sees when the path cannot be used.
    Inspected(i32, Result<Selection, String>),
    Progress(fetch::Progress),
    Changed(Result<Store, Error>),
}

enum Change {
    Install { entry: Mod, helpers: Vec<Helper> },
    Import(Selection),
    Enable(Installed, bool),
    Remove(Installed),
}

impl Library {
    fn load(&mut self, folder: Option<&Path>) {
        self.folder = folder.map(Path::to_owned);
        self.revision = self.revision.wrapping_add(1);
        self.problems.clear();
        self.problem = None;
        self.unreadable = None;
        self.store = match folder.map(Store::read) {
            Some(Ok(store)) => store,
            Some(Err(error)) => {
                self.unreadable = Some(words::mod_error(&error));
                Store::default()
            }
            None => Store::default(),
        };
    }

    /// Reads the store again: a person can repair, delete or change it with a file manager while
    /// the window is open. Every card keeps its key and its problem while the store is the same.
    pub(super) fn reload(&mut self) {
        self.reload_other();
        let Some(folder) = self.folder.clone().filter(|_| self.work.is_none()) else {
            return;
        };
        match Store::read(&folder) {
            Ok(store) if store == self.store => self.unreadable = None,
            Ok(_) | Err(_) => self.load(Some(&folder)),
        }
    }

    /// Reads again where larp loads mods of its own from and how many it holds.
    pub(super) fn reload_other(&mut self) {
        self.other = self.other_source();
    }

    fn other_source(&self) -> Option<OtherFolder> {
        #[cfg(test)]
        if let Some(base) = &self.other_door {
            return other_folder_in(Some(base.as_os_str()));
        }
        other_folder()
    }

    fn installed_key(&self, item: &Installed) -> String {
        format!("{}:{}:{}", self.revision, item.slot(), item.enabled())
    }

    fn listed_key(&self, serial: u64, entry: &Mod) -> String {
        format!("{}:list:{serial}:{}", self.revision, entry.id)
    }

    fn card(
        &self,
        offers: &[Mod],
        helpers: &[Helper],
        listed: Option<&Mod>,
        installed: Option<&Installed>,
        key: String,
    ) -> ModCard {
        // An older record of a listed id that is not the card keeps the listed name and maker.
        let offer = listed.or_else(|| {
            let id = installed.and_then(|item| item.id())?;
            offers.iter().find(|entry| entry.id == id)
        });
        let (id, name, line, source, credits, maker, group, tested, update) =
            match (offer, installed) {
                (Some(entry), item) => (
                    entry.id.clone(),
                    entry.name.clone(),
                    entry.line.clone(),
                    words::MOD_CURATED,
                    format!("{}  /  {}", entry.licence, entry.credits),
                    entry.maker.clone().unwrap_or_default(),
                    entry
                        .group
                        .clone()
                        .unwrap_or_else(|| words::MOD_OTHER.to_owned()),
                    entry.tested,
                    listed.is_some() && item.is_some_and(|_| self.store.waits(entry, helpers)),
                ),
                (None, Some(item)) => (
                    item.id()
                        .map_or_else(|| item.slot().to_owned(), str::to_owned),
                    item.name().to_owned(),
                    String::new(),
                    if item.is_local() {
                        words::MOD_LOCAL
                    } else {
                        words::MOD_DELISTED
                    },
                    String::new(),
                    String::new(),
                    String::new(),
                    false,
                    false,
                ),
                (None, None) => unreachable!("a card has an offer or an installation"),
            };
        let listed_key = listed.map(ListedKey::of);
        let clashes = installed
            .filter(|item| !item.enabled())
            .map_or_else(Vec::new, |item| self.conflict_problems(item, offers));
        let mut problems = Vec::new();
        if let Some(problem) = self.problems.get(&ProblemKey::Action(key.clone()))
            && (clashes.is_empty() || *problem != words::mod_error(&Error::Conflict))
        {
            problems.push(problem.clone());
        }
        if let Some(id) = &listed_key
            && let Some(problem) = self.problems.get(&ProblemKey::Listed(id.clone()))
        {
            problems.push(problem.clone());
        }
        problems.extend(clashes);
        let work = self.work.as_ref().filter(|work| match &work.listed {
            Some(id) => listed_key.as_ref() == Some(id),
            None => work.key == key,
        });
        let action = work
            .filter(|work| work.listed.is_some())
            .map_or(key, |work| work.key.clone());
        ModCard {
            key: action,
            id,
            name,
            source: source.to_owned(),
            line,
            credits,
            maker,
            group,
            tested,
            update,
            blocked: false,
            enabled: installed.map(Installed::enabled),
            problem: (!problems.is_empty()).then(|| problems.join(" ")),
            work: work.map(|work| work.label.clone()),
            progress: work.and_then(|work| work.progress),
            cancel: work.is_some_and(|work| work.downloading),
        }
    }

    /// One sentence for each mod that holds this off mod back: the first file and how many more
    /// of its files, with the origin only where two installed mods share a name.
    fn conflict_problems(&self, item: &Installed, offers: &[Mod]) -> Vec<String> {
        let shown = |owner: &Installed| -> String {
            owner
                .id()
                .and_then(|id| offers.iter().find(|entry| entry.id == id))
                .map_or_else(|| owner.name().to_owned(), |entry| entry.name.clone())
        };
        let names: Vec<String> = self.store.installed().iter().map(&shown).collect();
        let mut owners: Vec<(String, bool, String, Vec<&str>)> = Vec::new();
        for clash in self.store.conflicts(item) {
            let slot = clash.owner.slot();
            if let Some(owner) = owners.iter_mut().find(|(owner, _, _, _)| owner == slot) {
                owner.3.push(clash.path);
            } else {
                owners.push((
                    slot.to_owned(),
                    clash.owner.is_local(),
                    shown(clash.owner),
                    vec![clash.path],
                ));
            }
        }
        owners
            .into_iter()
            .map(|(_, local, mut name, paths)| {
                if names
                    .iter()
                    .filter(|other| other.as_str() == name.as_str())
                    .count()
                    > 1
                {
                    name.push_str(if local { " (local)" } else { " (curated)" });
                }
                let first = paths.first().copied().unwrap_or_default();
                if paths.len() == 1 {
                    format!("{name} already uses {first}.")
                } else {
                    format!(
                        "{name} already uses {first} and {} more of its files.",
                        paths.len() - 1
                    )
                }
            })
            .collect()
    }

    fn orphan_problems(&self, offered: &[ListedKey]) -> Vec<(ProblemKey, String)> {
        self.problems
            .iter()
            .filter_map(|(key, problem)| match key {
                ProblemKey::Listed(id) if !offered.contains(id) => {
                    Some((key.clone(), problem.clone()))
                }
                _ => None,
            })
            .collect()
    }

    fn cards(&self, serial: u64, offers: &[Mod], helpers: &[Helper]) -> Vec<ModCard> {
        let mut cards = Vec::new();
        let mut paired = HashSet::new();
        for entry in offers {
            let item = self.store.listed(&entry.id);
            if let Some(item) = item {
                paired.insert(item.slot().to_owned());
            }
            let key = item.map_or_else(
                || self.listed_key(serial, entry),
                |item| self.installed_key(item),
            );
            cards.push(self.card(offers, helpers, Some(entry), item, key));
        }
        for item in self.store.installed() {
            if paired.contains(item.slot()) {
                continue;
            }
            cards.push(self.card(offers, helpers, None, Some(item), self.installed_key(item)));
        }
        cards
    }

    /// Puts on each card what `list` says against its installed mod: under its name, or on a
    /// blocked one as its problem, before why its last change failed.
    fn show_dropped(&self, list: &List, cards: &mut [ModCard]) {
        for item in self.store.installed() {
            let Some(entry) = mods::dropped(list, item) else {
                continue;
            };
            let key = self.installed_key(item);
            let Some(card) = cards.iter_mut().find(|card| card.key == key) else {
                continue;
            };
            match entry.reason {
                Reason::Malware => {
                    card.blocked = true;
                    let failed = self.problems.get(&ProblemKey::Action(key)).cloned();
                    card.problem = Some(words::with_problem(words::blocked(&entry.text), failed));
                }
                Reason::Broken | Reason::Discontinued => card.line.clone_from(&entry.text),
            }
        }
    }
}

impl Worker {
    pub(super) fn changing_mod(&self) -> bool {
        self.library.work.is_some()
    }

    pub(super) fn discard_mod(&mut self) {
        self.give_up_window(|choice| matches!(choice, Choice::ModFile | Choice::ModFolder));
        if let Some(Request {
            step: Step::Inspecting(cancel),
            ..
        }) = self.library.selection.take()
        {
            cancel.cancel();
        }
        self.library.consent = None;
    }

    pub(super) fn end_mod_work(&mut self) {
        self.discard_mod();
        if let Some(work) = self.library.work.take() {
            work.cancel.cancel();
            if let Err(panic) = work.thread.join() {
                std::panic::resume_unwind(panic);
            }
        }
    }

    pub(super) fn mod_work(&self) -> Option<String> {
        (self.changing_mod()
            || matches!(
                self.library.selection,
                Some(Request {
                    step: Step::Inspecting(_),
                    ..
                })
            ))
        .then(|| "Wait for the mod change to finish.".to_owned())
    }

    fn mods_unavailable(&self) -> Option<String> {
        if let Some(job) = &self.job {
            let why = match job.kind {
                Kind::Game => "Mods can't change while the game is running or getting ready.",
                #[cfg(target_os = "linux")]
                Kind::Winecfg if job.open => words::WINECFG_OPEN,
                #[cfg(target_os = "linux")]
                Kind::Reset | Kind::Winecfg => words::WINDOWS_FOLDER,
            };
            return Some(why.to_owned());
        }
        self.folder_refusal()
            .or_else(|| self.library.unreadable.clone())
            .or_else(|| self.build_work_underway())
            .or_else(|| self.save_work())
    }

    /// Whether [`Self::mods_unavailable`] tells of a folder that cannot be opened or a list of mods
    /// that cannot be read. A folder another launcher holds is only waited for.
    pub(super) fn mods_fault(&self) -> bool {
        self.job.is_none()
            && self.refused_at.is_none()
            && (self.folder_refusal().is_some() || self.library.unreadable.is_some())
    }

    pub(super) fn mods_shown(&mut self) -> Mods {
        let folder = self.state.as_ref().map(State::data_folder);
        if self.library.folder.as_deref() != folder {
            self.discard_mod();
            self.library
                .load(self.state.as_ref().map(State::data_folder));
        }
        self.switch_off_blocked();
        let (cards, offered) = match self.updates.as_ref() {
            None => (self.library.cards(0, &[], &[]), Vec::new()),
            Some(updates) => updates.with_lists(|lists| {
                let list = lists.current();
                let offered: Vec<ListedKey> = list.mods.iter().map(ListedKey::of).collect();
                let mut cards = self.library.cards(list.serial, &list.mods, &list.helpers);
                self.library.show_dropped(list, &mut cards);
                (cards, offered)
            }),
        };
        for (key, sentence) in self.library.orphan_problems(&offered) {
            self.library.problems.remove(&key);
            self.library.problem = Some(match self.library.problem.take() {
                Some(older) => format!("{older} {sentence}"),
                None => sentence,
            });
        }
        let library = &self.library;
        let mut shown = Mods {
            cards,
            unread: library.folder.is_none() || library.unreadable.is_some(),
            problem: library.problem.clone(),
            status: self.mods_unavailable(),
            choosing: false,
            request: library.selection.as_ref().map(|request| request.number),
            warning: None,
            typing: None,
            consent: library.consent.clone(),
            other_mods: library.other.as_ref().map(|other| other.count),
        };
        // A local mod has no card yet.
        if let Some(request) = &library.selection {
            match &request.step {
                Step::Choosing => {
                    shown.status = Some("Choosing a mod…".to_owned());
                    shown.choosing = true;
                }
                Step::Inspecting(_) => shown.status = Some("Checking mod files…".to_owned()),
                Step::Failed(problem) => shown.problem = Some(problem.clone()),
                Step::Warning(chosen) => {
                    shown.warning = Some(ModWarning {
                        request: request.number,
                        name: chosen.name().to_owned(),
                        count: chosen.count(),
                    });
                }
                Step::Typing { choice, why } => {
                    shown.typing = Some(ModTyping {
                        folder: *choice == Choice::ModFolder,
                        why: why.clone(),
                    });
                }
            }
        }
        if let Some(work) = &library.work
            && !shown.cards.iter().any(|card| card.key == work.key)
        {
            shown.status = Some(work.label.clone());
        }
        shown
    }

    /// Turns off the mods the list calls malware, one after the other as their switches would.
    /// One that did not go off is tried again before each start.
    fn switch_off_blocked(&mut self) {
        let Some(updates) = &self.updates else {
            return;
        };
        let store = &self.library.store;
        let Some(item) = updates.with_lists(|lists| mods::blocked(lists.current(), store)) else {
            return;
        };
        let (item, key) = (item.clone(), self.library.installed_key(item));
        let failed = ProblemKey::Action(key.clone());
        if !self.library.problems.contains_key(&failed)
            && self.mods_unavailable().is_none()
            && self.mod_work().is_none()
        {
            self.change_mod(key, Change::Enable(item, false));
        }
    }

    pub(super) fn mod_action(&mut self, action: ModAction) {
        if let ModAction::Discard(number) = action {
            if self
                .library
                .selection
                .as_ref()
                .is_some_and(|request| request.number == number)
            {
                self.discard_mod();
            }
            return;
        }
        if self.screen.page != Page::Mods {
            return;
        }
        if let ModAction::Typed(path) = &action {
            self.mod_typed(path.clone());
            return;
        }
        if matches!(&action, ModAction::StopTyping) {
            self.discard_mod();
            return;
        }
        if let ModAction::Cancel(key) = &action {
            if let Some(work) = &self.library.work
                && work.key == *key
                && work.downloading
            {
                work.cancel.cancel();
            }
            return;
        }
        if matches!(action, ModAction::OpenOtherFolder) {
            self.open_other_mods();
            return;
        }
        if let ModAction::ConfirmInstall(yes) = action {
            let Some(key) = self.library.consent.take() else {
                return;
            };
            if yes {
                // The yes is kept the moment the question is answered, before anything can fail.
                self.more.mods_agreed = true;
                self.touched = true;
                self.save();
                self.install_listed(key);
            }
            return;
        }
        if self.mods_unavailable().is_some() || self.mod_work().is_some() {
            return;
        }
        if let ModAction::Confirm(number) = action {
            if self.library.selection.as_ref().is_some_and(|request| {
                request.number == number && matches!(request.step, Step::Warning(_))
            }) && let Some(Request {
                step: Step::Warning(selection),
                ..
            }) = self.library.selection.take()
            {
                self.change_mod(String::new(), Change::Import(selection));
            }
            return;
        }
        if let Some(request) = &self.library.selection {
            if !matches!(request.step, Step::Failed(_)) {
                return;
            }
            self.discard_mod();
        }
        match action {
            ModAction::ChooseFile(number) => self.choose_mod(number, Choice::ModFile),
            ModAction::ChooseFolder(number) => self.choose_mod(number, Choice::ModFolder),
            ModAction::Install(key) => {
                #[cfg(windows)]
                if !self.more.mods_agreed
                    && let Some((entry, _)) = self.offered(&key)
                    && self.library.store.listed(&entry.id).is_none()
                {
                    self.library.consent = Some(key);
                    return;
                }
                self.install_listed(key);
            }
            ModAction::Update(key) => {
                let Some(item) = self
                    .library
                    .store
                    .installed()
                    .iter()
                    .find(|item| self.library.installed_key(item) == key)
                    .cloned()
                else {
                    return;
                };
                let Some(id) = item.id().map(str::to_owned) else {
                    return;
                };
                let Some(updates) = self.updates.as_ref() else {
                    return;
                };
                let offered = updates.with_lists(|lists| {
                    let list = lists.current();
                    list.mods
                        .iter()
                        .find(|entry| entry.id == id)
                        .filter(|entry| self.library.store.waits(entry, &list.helpers))
                        .map(|entry| (entry.clone(), list.helpers.clone()))
                });
                if let Some((entry, helpers)) = offered {
                    self.change_mod(key, Change::Install { entry, helpers });
                }
            }
            ModAction::Enable(key, on) => {
                if !(on && self.is_blocked(&key)) {
                    self.change_installed(key, |item| Change::Enable(item, on));
                }
            }
            ModAction::Remove(key) => self.change_installed(key, Change::Remove),
            ModAction::Cancel(_)
            | ModAction::Discard(_)
            | ModAction::Confirm(_)
            | ModAction::ConfirmInstall(_)
            | ModAction::OpenOtherFolder
            | ModAction::Typed(_)
            | ModAction::StopTyping => {}
        }
    }

    /// Whether the list in use calls the installed mod behind `key` malware.
    fn is_blocked(&self, key: &str) -> bool {
        let mut installed = self.library.store.installed().iter();
        let item = installed.find(|item| self.library.installed_key(item) == key);
        let Some((item, updates)) = item.zip(self.updates.as_ref()) else {
            return false;
        };
        updates.with_lists(|lists| {
            let entry = mods::dropped(lists.current(), item);
            entry.is_some_and(|entry| entry.reason == Reason::Malware)
        })
    }

    /// The listed mod behind `key`, in the list in use, with the list's helpers.
    fn offered(&self, key: &str) -> Option<(Mod, Vec<Helper>)> {
        let updates = self.updates.as_ref()?;
        updates.with_lists(|lists| {
            let list = lists.current();
            list.mods
                .iter()
                .find(|entry| self.library.listed_key(list.serial, entry) == key)
                .map(|entry| (entry.clone(), list.helpers.clone()))
        })
    }

    /// Installs the listed mod behind `key`, when the list in use still offers it and it is not
    /// installed.
    fn install_listed(&mut self, key: String) {
        if let Some((entry, helpers)) = self.offered(&key)
            && self.library.store.listed(&entry.id).is_none()
        {
            self.change_mod(key, Change::Install { entry, helpers });
        }
    }

    /// Opens the folder larp loads mods of its own from in the system's file manager, on a
    /// thread of its own.
    fn open_other_mods(&mut self) {
        let Some(folder) = self
            .library
            .other
            .as_ref()
            .map(|other| other.folder.clone())
        else {
            return;
        };
        let portal = self.parts.portal.clone();
        let log = Arc::clone(&self.parts.log);
        if let Err(error) = thread::Builder::new()
            .name("other mods open".into())
            .spawn(move || {
                if let Err(error) = portal.open_folder(&folder) {
                    log(&format!("opening {}: {error}", folder.display()));
                }
            })
        {
            self.log("the other mods open thread", &error);
        }
    }

    /// Inspects the path the person typed in place of the chooser that did not open.
    fn mod_typed(&mut self, path: PathBuf) {
        let Some(Request {
            number,
            step: Step::Typing { choice, .. },
        }) = self.library.selection.take()
        else {
            return;
        };
        self.inspect_mod(number, choice == Choice::ModFolder, path);
    }

    fn inspect_mod(&mut self, number: i32, folder: bool, path: PathBuf) {
        let cancel = Cancel::default();
        self.library.selection = Some(Request {
            number,
            step: Step::Inspecting(cancel.clone()),
        });
        self.mod_thread(move |sender| {
            let answer = inspect_mod_path(&path, folder, &cancel);
            deliver(&sender, Message::Mod(Reply::Inspected(number, answer)));
        });
    }

    fn change_installed(&mut self, key: String, make: impl FnOnce(Installed) -> Change) {
        if let Some(item) = self
            .library
            .store
            .installed()
            .iter()
            .find(|item| self.library.installed_key(item) == key)
        {
            self.change_mod(key, make(item.clone()));
        }
    }

    fn choose_mod(&mut self, number: i32, choice: Choice) {
        if number <= self.library.last_request {
            return;
        }
        self.library.last_request = number;
        self.library.problem = None;
        self.library.selection = Some(Request {
            number,
            step: Step::Choosing,
        });
        self.choose(choice);
    }

    /// Takes the answer of the desktop's window for a mod, unless the request it was for was
    /// discarded.
    pub(super) fn mod_chosen(
        &mut self,
        choice: Choice,
        answer: Result<Option<PathBuf>, PortalError>,
    ) {
        let Some(Request {
            number,
            step: Step::Choosing,
        }) = self.library.selection
        else {
            return;
        };
        match answer {
            Ok(None) => self.discard_mod(),
            Err(error) => {
                // The Linux portal's way of saying the window gave no file is no fault to log.
                #[cfg(target_os = "linux")]
                let quiet = matches!(error, PortalError::NotAFile(_));
                #[cfg(not(target_os = "linux"))]
                let quiet = false;
                if !quiet {
                    self.log("the mod chooser", &error);
                }
                // No chooser opened: the box takes the path to type, as Play and Folders do.
                let why = self.unopened_chooser(&error);
                self.library.selection = Some(Request {
                    number,
                    step: Step::Typing { choice, why },
                });
            }
            Ok(Some(path)) => self.inspect_mod(number, choice == Choice::ModFolder, path),
        }
    }

    fn mod_thread(&mut self, run: impl FnOnce(Sender<Message>) + Send + 'static) {
        let sender = self.sender.clone();
        if let Err(error) = thread::Builder::new()
            .name("mod selection".into())
            .spawn(move || run(sender))
        {
            self.log("the mod selection", &error);
            if let Some(request) = &mut self.library.selection {
                request.step = Step::Failed(words::FAULT.to_owned());
            }
        }
    }

    pub(super) fn mod_reply(&mut self, reply: Reply) {
        match reply {
            Reply::Inspected(number, result) => {
                let Some(Request {
                    number: current,
                    step: Step::Inspecting(_),
                }) = &self.library.selection
                else {
                    return;
                };
                if number != *current {
                    return;
                }
                let step = match result {
                    Ok(selection) => Step::Warning(selection),
                    Err(sentence) => {
                        self.log("inspecting the mod", &sentence);
                        Step::Failed(sentence)
                    }
                };
                self.library.selection = Some(Request { number, step });
            }
            Reply::Progress(progress) => {
                if let Some(work) = &mut self.library.work {
                    work.label = words::build_work(BuildWork::Installing(progress_shown(progress)));
                    work.progress = (progress.step == fetch::Step::Downloading
                        && progress.total != 0)
                        .then(|| words::share_percent(progress.done, progress.total));
                }
            }
            Reply::Changed(result) => {
                let Some(work) = self.library.work.take() else {
                    return;
                };
                if let Err(panic) = work.thread.join() {
                    std::panic::resume_unwind(panic);
                }
                match result {
                    Ok(store) => {
                        self.library.store = store;
                        self.library.revision = self.library.revision.wrapping_add(1);
                        self.library.problems.clear();
                    }
                    Err(Error::Cancelled | Error::Download(fetch::FetchError::Cancelled)) => {}
                    Err(error) => {
                        self.log("changing the mods", &error);
                        let sentence = words::mod_error(&error);
                        match problem_key(work.listed.as_ref(), &work.key) {
                            Some(target) => {
                                self.library.problems.insert(target, sentence);
                            }
                            None => {
                                self.library.problem = Some(sentence);
                            }
                        }
                        // A directory sync can fail after the new index becomes visible.
                        if let Some(folder) = &self.library.folder {
                            match Store::read(folder) {
                                Ok(store) if store != self.library.store => {
                                    self.library.store = store;
                                    self.library.revision = self.library.revision.wrapping_add(1);
                                    self.library.problem = Some(words::mod_error(&error));
                                }
                                Err(error) => {
                                    self.library.unreadable = Some(words::mod_error(&error));
                                }
                                Ok(_) => {}
                            }
                        }
                    }
                }
                // A Play may have failed on what this change mended.
                self.look_at_failure();
            }
        }
    }

    fn change_mod(&mut self, key: String, change: Change) {
        let listed = match &change {
            Change::Install { entry, .. } => Some(ListedKey::of(entry)),
            Change::Import(_) | Change::Enable(..) | Change::Remove(_) => None,
        };
        let Some(state) = self.state.as_mut() else {
            return;
        };
        let data = match launch::is_running(state.data_folder()) {
            Ok(false) => state
                .judge()
                .map_err(|error| words::start_error(&error, self.parts.home.as_deref())),
            Ok(true) => Err(words::mod_error(&Error::Busy)),
            Err(error) => Err(words::mod_error(&Error::GameState(error))),
        };
        let data = match data {
            Ok(data) => data,
            Err(problem) => {
                match problem_key(listed.as_ref(), &key) {
                    Some(target) => {
                        self.library.problems.insert(target, problem);
                    }
                    None => {
                        self.library.problem = Some(problem);
                    }
                }
                return;
            }
        };
        #[cfg(windows)]
        if let Some(sentence) = self.too_long(&data, &change) {
            match problem_key(listed.as_ref(), &key) {
                Some(target) => {
                    self.library.problems.insert(target, sentence);
                }
                None => {
                    self.library.problem = Some(sentence);
                }
            }
            return;
        }
        if let Some(target) = problem_key(listed.as_ref(), &key) {
            self.library.problems.remove(&target);
        }
        self.library.problem = None;
        let cancel = Cancel::default();
        let stop = cancel.clone();
        let sender = self.sender.clone();
        let downloading = matches!(change, Change::Install { .. });
        let conduct = fetch::Conduct::RELEASED;
        #[cfg(test)]
        let conduct = self.library.server.map_or(conduct, fetch::Conduct::through);
        let label = match &change {
            Change::Import(_) => "Copying mod files…",
            Change::Enable(_, true) => "Turning on…",
            Change::Enable(_, false) => "Turning off…",
            Change::Remove(_) => "Removing…",
            Change::Install { .. } => "Starting the download…",
        }
        .to_owned();
        match thread::Builder::new()
            .name("mod change".into())
            .spawn(move || {
                let result = change.apply(&data, &stop, &sender, &conduct);
                drop(data);
                deliver(&sender, Message::Mod(Reply::Changed(result)));
            }) {
            Ok(thread) => {
                self.library.work = Some(Work {
                    key,
                    listed,
                    cancel,
                    label,
                    progress: None,
                    downloading,
                    thread,
                })
            }
            Err(error) => {
                self.log("changing the mods", &error);
                let fault = words::FAULT.to_owned();
                match problem_key(listed.as_ref(), &key) {
                    Some(target) => {
                        self.library.problems.insert(target, fault);
                    }
                    None => {
                        self.library.problem = Some(fault);
                    }
                }
            }
        }
    }

    /// The sentence for a change with a file that would lie past 259 UTF-16 units at the game's
    /// path, in the start folder of the larp or build chosen now.
    #[cfg(windows)]
    fn too_long(&self, data: &DataFolder, change: &Change) -> Option<String> {
        let updates = self.updates.as_ref()?;
        let files = self.start_files(updates, &self.more, data.path()).ok()?;
        let (name, paths): (&str, Vec<&str>) = match change {
            Change::Install { entry, helpers } => {
                (entry.name.as_str(), install_paths(entry, helpers))
            }
            Change::Import(selection) => (selection.name(), selection.paths().collect()),
            Change::Enable(..) | Change::Remove(_) => return None,
        };
        setup::check_mod_paths(data.path(), &files, name, paths)
            .err()
            .map(|error| error.to_string())
    }
}

/// The places below the mods folder of a listed mod and of each helper it needs.
#[cfg(windows)]
fn install_paths<'a>(entry: &'a Mod, helpers: &'a [Helper]) -> Vec<&'a str> {
    let files = entry.files.iter().chain(
        entry
            .needs
            .iter()
            .filter_map(|id| helpers.iter().find(|helper| helper.id == *id))
            .flat_map(|helper| &helper.files),
    );
    files
        .flat_map(|part| part.installed.iter().map(String::as_str))
        .collect()
}

/// Inspects a chosen or typed mod path as a FILE or FOLDER, with the sentence a person sees when
/// it cannot be used.
fn inspect_mod_path(path: &Path, folder: bool, cancel: &Cancel) -> Result<Selection, String> {
    if !path.is_absolute() {
        return Err(words::MOD_FULL_PATH.to_owned());
    }
    let path = past_links(path).map_err(|error| inspect_error(&error, folder))?;
    // The kind is checked before the files, which report a swapped kind only as a change.
    match std::fs::symlink_metadata(&path) {
        Ok(metadata) if (metadata.is_dir() && !folder) || (metadata.is_file() && folder) => {
            return Err(words::mod_wrong_kind(folder));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(mod_missing(folder));
        }
        Ok(_) | Err(_) => {}
    }
    mods::inspect_kind(&path, Some(folder), cancel).map_err(|error| inspect_error(&error, folder))
}

/// The sentence of an inspection that could not use the path.
fn inspect_error(error: &Error, folder: bool) -> String {
    if let Error::File(cause) = error
        && cause.kind() == std::io::ErrorKind::NotFound
    {
        return mod_missing(folder);
    }
    words::mod_error(error)
}

fn mod_missing(folder: bool) -> String {
    if folder {
        words::MOD_FOLDER_MISSING.to_owned()
    } else {
        words::MOD_FILE_MISSING.to_owned()
    }
}

/// A home or a downloads folder is often a link to another drive, and the person went through it to
/// make the choice. The choice itself stays as it is, so that one which is a link is refused.
fn past_links(path: &Path) -> Result<PathBuf, Error> {
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(Error::Path);
    };
    Ok(folder.canonicalize()?.join(name))
}

/// Where larp loads mods of its own from: `%LOCALAPPDATA%\larp\mods`, on Windows.
#[cfg(windows)]
fn other_folder() -> Option<OtherFolder> {
    other_folder_in(std::env::var_os("LOCALAPPDATA").as_deref())
}

/// Another system has no folder where larp loads mods of its own.
#[cfg(not(windows))]
fn other_folder() -> Option<OtherFolder> {
    None
}

/// The folder under `%LOCALAPPDATA%` that larp loads mods of its own from, `larp\mods`, and how
/// many `.dll` and `.asi` files lie directly in it. `None` when the variable names no absolute
/// folder, the folder cannot be read or it holds no such file.
#[cfg(any(windows, test))]
pub(super) fn other_folder_in(local_appdata: Option<&std::ffi::OsStr>) -> Option<OtherFolder> {
    let base = local_appdata.map(Path::new)?;
    if base.as_os_str().is_empty() || !base.is_absolute() {
        return None;
    }
    let folder = base.join("larp").join("mods");
    let count = count_code_files(&folder)?;
    Some(OtherFolder { folder, count })
}

/// How many `.dll` and `.asi` files lie directly in `folder`, in any case of letters. `None`
/// when the folder cannot be read or holds none; a folder inside it does not count.
#[cfg(any(windows, test))]
#[expect(
    clippy::filetype_is_file,
    reason = "a folder named like a code file is no regular file and larp loads none from it"
)]
pub(super) fn count_code_files(folder: &Path) -> Option<usize> {
    let count = std::fs::read_dir(folder)
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter(|entry| {
            entry.path().extension().is_some_and(|extension| {
                extension.eq_ignore_ascii_case("dll") || extension.eq_ignore_ascii_case("asi")
            })
        })
        .count();
    (count > 0).then_some(count)
}

impl Change {
    fn apply(
        self,
        data: &DataFolder,
        cancel: &Cancel,
        sender: &Sender<Message>,
        conduct: &fetch::Conduct,
    ) -> Result<Store, Error> {
        match self {
            Self::Install { entry, helpers } => {
                mods::install_with(conduct, data, &entry, &helpers, cancel, &mut |progress| {
                    deliver(sender, Message::Mod(Reply::Progress(progress)));
                })
            }
            Self::Import(selection) => selection.import(data, cancel),
            Self::Enable(item, enabled) => mods::set_enabled(data, &item, enabled),
            Self::Remove(item) => mods::remove(data, &item),
        }
    }
}
