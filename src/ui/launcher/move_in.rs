//! Bringing another port's things over: the look on a worker, the list, the copy and the result.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::SystemTime;

use super::{Choice, Message, Worker, deliver, words};
use crate::engine::fetch::{self, Cancel};
use crate::engine::move_in::{self, Failure, List, Outcome, SaveState};
use crate::engine::state::Settings;
use crate::ui::PortalError;
use crate::ui::screen::{
    MoveInAction, MoveInCard, MoveInCopy, MoveInList, MoveInResult, MoveInRow, Page,
};

/// Whether CLEAN UP and LATER stand in the result.
pub(crate) fn clean_up_offered() -> bool {
    false
}

/// What one row of the list stands for in the list the look returned.
#[derive(Clone, Copy, Debug)]
enum Target {
    Game,
    Save(usize),
    Settings,
    Mod(usize),
}

/// The look, the list and the copy of the move-in.
#[derive(Default)]
pub(super) struct Work {
    /// Counts the looks begun; answers of an older one are dropped.
    looks: u64,
    /// Counts the copies begun; progress and answers of an older one are dropped.
    copies: u64,
    /// The last look: the list the card and the list box show.
    found: Option<List>,
    /// What each row of the list box is, in the same order.
    targets: Vec<Target>,
    /// The folders "Choose a folder" picked for this list.
    picked: Vec<PathBuf>,
    /// The copy under way.
    pub(super) cancel: Option<Cancel>,
    /// The settings as the copy found them, to put its changes on top of the person's.
    before: Option<Settings>,
    /// The look under way was asked for by the Saves page's BRING OVER.
    from_saves: bool,
    /// The look under way has not answered yet.
    looking: bool,
    /// The game the last look was made from, to look anew when the game is picked.
    pub(super) looked_game: Option<(Option<PathBuf>, Option<PathBuf>)>,
}

impl Worker {
    /// Removes a stopped copy's staging folder and looks at the other ports when the offer is
    /// not yet answered.
    pub(super) fn move_in_start(&mut self) {
        if let Some(state) = self.state.as_mut()
            && let Ok(data) = state.judge()
        {
            move_in::clear_work(&data);
        }
        if self.state.is_some() && !self.more.move_in_done {
            self.move_in_look();
        }
    }

    /// The folders the look reads: this computer's from the environment, or in a test that hands
    /// the window a home of its own, the usual folders below that home.
    fn move_in_homes(&self) -> Option<move_in::Homes> {
        let root = self.parts.home.as_deref()?;
        let env = move_in::Homes::from_environment();
        if env.as_ref().is_some_and(|homes| homes.home == root) {
            return env;
        }
        let dir = |name: &str| root.join(name);
        #[cfg(target_os = "linux")]
        {
            Some(move_in::Homes {
                home: root.to_owned(),
                dirs: [dir("Downloads"), dir("Desktop"), dir("Documents")],
                config: root.join(".config"),
                data: root.join(".local/share"),
                cache: root.join(".cache"),
            })
        }
        #[cfg(windows)]
        {
            Some(move_in::Homes {
                home: root.to_owned(),
                dirs: [dir("Downloads"), dir("Desktop"), dir("Documents")],
                config: root.join("Roaming"),
                local: root.join("Local"),
            })
        }
    }

    pub(super) fn move_in_look(&mut self) {
        let Some(homes) = self.move_in_homes() else {
            return;
        };
        let settings = self.live_settings();
        self.move_in.looked_game = Some((settings.game_folder.clone(), settings.game_exe.clone()));
        self.move_in.looking = true;
        let picked = self.move_in.picked.clone();
        self.move_in.looks = self.move_in.looks.wrapping_add(1);
        let number = self.move_in.looks;
        let sender = self.sender.clone();
        let log = Arc::clone(&self.parts.log);
        let spawned = thread::Builder::new()
            .name("move-in look".into())
            .spawn(move || {
                let list = move_in::look_with(&homes, &settings, &picked);
                deliver(&sender, Message::MoveInLooked(number, Box::new(list)));
            });
        if let Err(error) = spawned {
            log(&format!("the move-in look thread: {error}"));
        }
        if self.screen.move_in.list.is_some() {
            self.show_move_in_list();
        }
    }

    /// What the look of this number found.
    pub(super) fn move_in_looked(&mut self, number: u64, list: List) {
        if number != self.move_in.looks {
            return;
        }
        self.move_in.looking = false;
        if self.move_in.from_saves && self.screen.page != Page::Saves {
            self.move_in.from_saves = false;
            self.screen.move_in.list = None;
            return;
        }
        self.move_in.from_saves = false;
        self.move_in.found = Some(list);
        if let Some(shown) = &mut self.screen.move_in.list {
            shown.problem.clear();
        }
        if self.screen.move_in.list.is_some() {
            self.show_move_in_list();
        }
        self.show_move_in();
    }

    /// The folder "Choose a folder" of the list picked, or why none came.
    pub(super) fn move_in_chosen(&mut self, answer: Result<Option<PathBuf>, PortalError>) {
        match answer {
            Ok(Some(path)) => {
                self.move_in.picked.push(path);
                self.move_in_look();
            }
            Ok(None) => {}
            Err(error) => {
                self.log("the desktop's window to choose in", &error);
                let why = self.unopened_chooser(&error);
                if let Some(list) = &mut self.screen.move_in.list {
                    list.problem = why;
                }
            }
        }
    }

    /// Whether SixStar knows the game's folder and exe now.
    fn game_known(&self) -> bool {
        let settings = match &self.state {
            Some(state) => state.settings(),
            None => &self.more,
        };
        settings.game_folder.is_some() && settings.game_exe.is_some()
    }

    /// Whether BRING OVER can run now: SixStar knows the game, or a source the list names is
    /// checked.
    fn can_bring(&self, list: &List) -> bool {
        self.game_known() || list.game.as_ref().is_some_and(|game| game.checked)
    }

    /// The settings as the window has them, which hold the game chosen in the slots.
    fn live_settings(&self) -> Settings {
        match &self.state {
            Some(state) => state.settings().clone(),
            None => self.more.clone(),
        }
    }

    /// Builds the list's rows and lines from the last look and the last look's cut.
    fn show_move_in_list(&mut self) {
        let problem = self
            .screen
            .move_in
            .list
            .as_ref()
            .map_or(String::new(), |shown| shown.problem.clone());
        if self.move_in.looking {
            self.move_in.targets.clear();
            self.screen.move_in.list = Some(MoveInList {
                problem,
                note: words::MOVE_IN_LOOKING.to_owned(),
                ..MoveInList::default()
            });
            return;
        }
        let Some(list) = &self.move_in.found else {
            self.move_in.targets.clear();
            self.screen.move_in.list = Some(MoveInList {
                problem,
                note: words::MOVE_IN_NOTHING.to_owned(),
                ..MoveInList::default()
            });
            return;
        };
        let (rows, targets) = move_in_rows(list, (self.parts.clock)());
        let ready = self.can_bring(list);
        let source = if list.places.len() == 1 {
            list.places[0].name.clone()
        } else {
            String::new()
        };
        let note = if list.cut {
            words::MOVE_IN_CUT.to_owned()
        } else if list.is_empty() {
            words::MOVE_IN_NOTHING.to_owned()
        } else {
            String::new()
        };
        self.move_in.targets = targets;
        self.screen.move_in.list = Some(MoveInList {
            rows,
            source,
            problem,
            ready,
            note,
            warning: if list.warning() {
                words::MOVE_IN_MOD_WARNING.to_owned()
            } else {
                String::new()
            },
        });
    }

    /// The card of the offer, unless the person answered it or something runs now.
    pub(super) fn show_move_in(&mut self) {
        let busy = matches!(self.screen.stage, crate::ui::screen::Stage::Running(_))
            || self.job.is_some()
            || self.shelf.working()
            || self.news.downloading()
            || self.external_game.is_some();
        let offer = if busy || self.more.move_in_done {
            None
        } else {
            self.move_in
                .found
                .as_ref()
                .filter(|list| !list.is_empty() && !list.holding().is_empty())
                .map(|list| {
                    let can = self.can_bring(list);
                    let (line, summary) = words::move_in_found(list, (self.parts.clock)());
                    MoveInCard {
                        line,
                        summary,
                        pick: if can {
                            String::new()
                        } else {
                            words::MOVE_IN_NO_GAME.to_owned()
                        },
                    }
                })
        };
        self.screen.move_in.offer = offer;
    }

    /// What the person asked of the card, the list, the copy or the result.
    pub(super) fn move_in_action(&mut self, action: MoveInAction) {
        // One copy runs at a time: while it does, nothing else begins.
        if self.move_in.cancel.is_some()
            && matches!(
                action,
                MoveInAction::OpenList
                    | MoveInAction::Look
                    | MoveInAction::BringOver
                    | MoveInAction::ChooseFolder
            )
        {
            return;
        }
        match action {
            MoveInAction::OpenList => {
                self.move_in.picked.clear();
                self.move_in.from_saves = false;
                self.screen.move_in.list = Some(MoveInList::default());
                self.move_in_look();
            }
            MoveInAction::NoThanks => {
                move_in::no_thanks(&mut self.more);
                self.save();
                self.screen.move_in.offer = None;
                self.screen.move_in.list = None;
            }
            MoveInAction::Look => {
                self.move_in.picked.clear();
                self.move_in.from_saves = true;
                self.screen.move_in.list = Some(MoveInList::default());
                self.move_in_look();
            }
            MoveInAction::Toggle(index, on) => {
                let Some(target) = self.move_in.targets.get(index).copied() else {
                    return;
                };
                let Some(list) = &mut self.move_in.found else {
                    return;
                };
                match target {
                    Target::Game => {
                        if let Some(row) = &mut list.game {
                            row.checked = on;
                        }
                    }
                    Target::Save(index) => {
                        if let Some(row) = list.saves.get_mut(index)
                            && row.gray.is_none()
                        {
                            row.checked = on;
                        }
                    }
                    Target::Settings => {
                        if let Some(row) = &mut list.settings
                            && row.place.is_some()
                        {
                            row.checked = on;
                        }
                    }
                    Target::Mod(index) => {
                        if let Some(row) = list.mods.get_mut(index)
                            && row.gray.is_none()
                        {
                            row.checked = on;
                        }
                    }
                }
                self.show_move_in_list();
            }
            MoveInAction::BringOver => self.move_in_bring(),
            MoveInAction::ChooseFolder => self.choose(Choice::MoveInFolder),
            MoveInAction::Cancel => {
                self.screen.move_in.list = None;
                self.move_in.picked.clear();
                self.move_in.from_saves = false;
                self.move_in_look();
            }
            MoveInAction::Stop => {
                if let Some(cancel) = &self.move_in.cancel {
                    cancel.cancel();
                }
            }
            MoveInAction::Later => self.screen.move_in.result = None,
            MoveInAction::CleanUp => {}
        }
    }

    /// The list's BRING OVER: the copy runs on a worker beside the window.
    fn move_in_bring(&mut self) {
        let Some(list) = self.move_in.found.clone() else {
            return;
        };
        if !self.can_bring(&list) {
            return;
        }
        let before = self.live_settings();
        // The game's folder the list names is the game's before the copy, so that the data folder
        // can be judged for it; the copy itself sets it in the settings it returns.
        if before.game_folder.is_none()
            && let Some(game) = &list.game
            && game.checked
            && let Some(state) = self.state.as_mut()
        {
            state.settings_mut().game_folder = Some(game.folder.clone());
            state.settings_mut().game_exe = Some(game.exe.clone());
        }
        let judged = match self.state.as_mut() {
            Some(state) => state.judge(),
            None => Err(crate::engine::state::StartError::GameNotChosen),
        };
        let data = match judged {
            Ok(data) => data,
            Err(error) => {
                if let Some(state) = self.state.as_mut() {
                    *state.settings_mut() = before;
                    if let Err(error) = state.save() {
                        self.log("saving the settings", &error);
                    }
                }
                self.log("the data folder", &error);
                let why = words::start_error(&error, self.parts.home.as_deref());
                if let Some(shown) = &mut self.screen.move_in.list {
                    shown.problem = why;
                }
                return;
            }
        };
        let mut settings = before.clone();
        let cancel = Cancel::default();
        self.move_in.cancel = Some(cancel.clone());
        self.move_in.before = Some(before);
        self.move_in.copies = self.move_in.copies.wrapping_add(1);
        let number = self.move_in.copies;
        let sender = self.sender.clone();
        let log = Arc::clone(&self.parts.log);
        let spawned = thread::Builder::new()
            .name("move-in copy".into())
            .spawn(move || {
                let outcome = move_in::bring_over(&data, &mut settings, &list, &cancel, &mut |p| {
                    deliver(&sender, Message::MoveInProgress(number, p));
                });
                deliver(
                    &sender,
                    Message::MoveInDone(number, Box::new((outcome, settings))),
                );
            });
        if let Err(error) = spawned {
            log(&format!("the move-in copy thread: {error}"));
            self.move_in.cancel = None;
            self.move_in.before = None;
            return;
        }
        self.screen.move_in.list = None;
        self.screen.move_in.result = None;
        self.screen.move_in.copying = Some(MoveInCopy {
            word: words::MOVE_IN_COPYING.to_owned(),
            done: 0,
            total: 0,
        });
        self.open(Page::Main);
    }

    /// How far the copy of this number is; `false` when the screen shows no change.
    pub(super) fn move_in_progress(&mut self, number: u64, progress: fetch::Progress) -> bool {
        if number != self.move_in.copies {
            return false;
        }
        let word = match progress.step {
            fetch::Step::Checking => words::MOVE_IN_CHECKING,
            fetch::Step::Downloading | fetch::Step::Waiting | fetch::Step::Unpacking => {
                words::MOVE_IN_COPYING
            }
        };
        let Some(copying) = &mut self.screen.move_in.copying else {
            return false;
        };
        if copying.word == word && copying.done == progress.done && copying.total == progress.total
        {
            return false;
        }
        word.clone_into(&mut copying.word);
        copying.done = progress.done;
        copying.total = progress.total;
        true
    }

    /// What the copy of this number brought over, with the settings it wrote.
    pub(super) fn move_in_done(&mut self, number: u64, outcome: &Outcome, returned: &Settings) {
        if number != self.move_in.copies {
            return;
        }
        self.move_in.cancel = None;
        self.screen.move_in.copying = None;
        let before = self
            .move_in
            .before
            .take()
            .unwrap_or_else(|| self.more.clone());
        // Only what the copy changed goes on top of what the person changed meanwhile.
        for (name, value) in &returned.profile_switches {
            if before.profile_switches.get(name) != Some(value)
                && self.more.profile_switches.get(name) == before.profile_switches.get(name)
            {
                self.more
                    .profile_switches
                    .insert(name.clone(), value.clone());
            }
        }
        for kept in &returned.brought_over {
            if !before.brought_over.contains(kept) {
                self.more.brought_over.push(kept.clone());
            }
        }
        if returned.move_in_done {
            self.more.move_in_done = true;
        }
        let current = self.live_settings();
        if current.game_folder == returned.game_folder
            && current.game_exe == returned.game_exe
            && before.game_folder != returned.game_folder
        {
            let mut next = self.more.clone();
            next.game_folder.clone_from(&returned.game_folder);
            next.game_exe.clone_from(&returned.game_exe);
            self.load_paths(&next);
            self.more = next;
        }
        self.save();
        self.refresh_saves();
        #[cfg(any(target_os = "linux", windows))]
        self.library.reload();
        let result = move_in_result(
            outcome,
            self.move_in.found.as_ref(),
            self.parts.home.as_deref(),
            (self.parts.clock)(),
        );
        self.screen.move_in.result = Some(result);
        self.show_move_in();
    }
}

/// The rows of the list, and what each stands for.
fn move_in_rows(list: &List, now: SystemTime) -> (Vec<MoveInRow>, Vec<Target>) {
    let groups = [
        list.game.is_some(),
        !list.saves.is_empty(),
        list.settings.is_some(),
        !list.mods.is_empty(),
    ]
    .into_iter()
    .filter(|&has| has)
    .count();
    // PLACEHOLDER(copy)
    let heading = |name: &str| {
        if groups > 1 {
            name.to_owned()
        } else {
            String::new()
        }
    };
    let mut rows = Vec::new();
    let mut targets = Vec::new();
    if let Some(game) = &list.game {
        rows.push(MoveInRow {
            heading: heading("GAME FOLDER"),
            // PLACEHOLDER(copy)
            name: "Game folder".to_owned(),
            source: game.source.clone(),
            line: game.folder.display().to_string(),
            off: false,
            toggle: true,
            checked: game.checked,
            gray: false,
        });
        targets.push(Target::Game);
    }
    for (index, save) in list.saves.iter().enumerate() {
        let source = &list.places[save.place].name;
        let player = save
            .name
            .strip_prefix(source.as_str())
            .and_then(|rest| rest.strip_prefix(", player "));
        let ago = save.seconds.map(|seconds| {
            words::ago(
                SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(seconds),
                now,
            )
            .to_lowercase()
        });
        let name = match (player, ago) {
            (Some(id), Some(ago)) => format!("Player {id}, last played {ago}"),
            (Some(id), None) => format!("Player {id}"),
            // PLACEHOLDER(copy): Last played <date>
            (None, Some(ago)) => format!("Last played {ago}"),
            // PLACEHOLDER(copy)
            (None, None) => "Save".to_owned(),
        };
        rows.push(MoveInRow {
            heading: if index == 0 {
                heading("SAVES")
            } else {
                String::new()
            },
            name,
            source: source.clone(),
            line: save.gray.map_or("", words::move_in_gray).to_owned(),
            off: false,
            toggle: true,
            checked: save.checked,
            gray: save.gray.is_some(),
        });
        targets.push(Target::Save(index));
    }
    if let Some(settings) = &list.settings {
        // PLACEHOLDER(copy)
        let name = if settings.place.is_some() {
            "Your settings".to_owned()
        } else if list.places.len() > 1 {
            format!(
                "Settings of {} can't be used by larp. SixStar picks them for your graphics card.",
                settings.name
            )
        } else {
            "Settings can't be used by larp. SixStar picks them for your graphics card.".to_owned()
        };
        let source = settings.place.map_or_else(
            || settings.name.clone(),
            |place| list.places[place].name.clone(),
        );
        rows.push(MoveInRow {
            heading: heading("SETTINGS"),
            name,
            source,
            line: String::new(),
            off: false,
            toggle: settings.place.is_some(),
            checked: settings.checked && settings.place.is_some(),
            gray: false,
        });
        targets.push(Target::Settings);
    }
    for (index, item) in list.mods.iter().enumerate() {
        rows.push(MoveInRow {
            heading: if index == 0 {
                heading("MODS")
            } else {
                String::new()
            },
            name: item.name.clone(),
            source: item.source.clone(),
            line: item.gray.map_or("", words::move_in_gray).to_owned(),
            off: item.off,
            toggle: true,
            checked: item.checked,
            gray: item.gray.is_some(),
        });
        targets.push(Target::Mod(index));
    }
    (rows, targets)
}

/// What one failure of a thing says in the result.
fn failure_reason(name: &str, error: &Failure, home: Option<&Path>) -> String {
    match error {
        Failure::SourceChanged => {
            let source = name.split(", player ").next().unwrap_or(name);
            words::move_in_close_source(source)
        }
        Failure::Cancelled => words::MOVE_IN_CANCELLED.to_owned(),
        Failure::NoGame => words::MOVE_IN_NO_GAME.to_owned(),
        Failure::OtherTitle => words::MOVE_IN_OTHER_TITLE.to_owned(),
        Failure::NoSpace { needed, missing } => words::too_little_space(*needed, *missing),
        Failure::Save(error) => super::saves::refusal_text(error, home),
        Failure::Settings(error) => words::changes_error(error),
        Failure::Mod(error) => words::mod_error(error),
    }
}

/// The most lines of each kind that stand in the result: with many failures Play keeps its room.
const MOST_LINES: usize = 4;

/// What BRING OVER did, as the card's place says it.
pub(super) fn move_in_result(
    outcome: &Outcome,
    found: Option<&List>,
    home: Option<&Path>,
    now: SystemTime,
) -> MoveInResult {
    if let Some(Failure::NoSpace { needed, missing }) = &outcome.refused {
        return MoveInResult {
            line: words::too_little_space(*needed, *missing),
            ..MoveInResult::default()
        };
    }
    let mut came: Vec<String> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    let mut missed: Vec<String> = Vec::new();
    if found.is_some_and(|list| list.cut) {
        notes.push(words::MOVE_IN_CUT.to_owned());
    }
    if outcome.game {
        came.push("your game folder".to_owned());
    }
    let in_play = outcome
        .saves
        .iter()
        .any(|save| matches!(&save.result, Ok(SaveState::InPlay)));
    for save in &outcome.saves {
        match &save.result {
            Ok(state) => {
                let seconds = found
                    .and_then(|list| list.saves.iter().find(|row| row.name == save.name))
                    .and_then(|row| row.seconds);
                let what = match seconds {
                    // PLACEHOLDER(copy)
                    Some(seconds) => format!(
                        "your save from {}",
                        words::ago(
                            SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(seconds),
                            now
                        )
                        .to_lowercase()
                    ),
                    None => "your save".to_owned(),
                };
                match state {
                    SaveState::InPlay => came.push(what),
                    SaveState::OnPage => {
                        // PLACEHOLDER(copy)
                        came.push(format!("{what} (on the Saves page)"));
                        let source = save.name.split(", player ").next().unwrap_or(&save.name);
                        notes.push(words::move_in_on_page(source, !in_play));
                    }
                }
            }
            Err(Failure::Cancelled) => {}
            Err(error) => {
                let name = &save.name;
                let reason = failure_reason(name, error, home);
                missed.push(format!("{name}: {reason}"));
            }
        }
    }
    match &outcome.settings {
        Some(Ok(result)) => {
            if result.changed > 0 {
                came.push(match result.changed {
                    1 => "1 setting".to_owned(),
                    count => format!("{count} settings"),
                });
            }
            if result.bindings {
                came.push("your key bindings".to_owned());
            }
            if result.refused > 0 {
                notes.push(words::move_in_refused(result.refused));
            }
        }
        Some(Err(Failure::Cancelled)) | None => {}
        Some(Err(error)) => {
            let reason = failure_reason("", error, home);
            missed.push(format!("Settings: {reason}"));
        }
    }
    let brought_mods = outcome
        .mods
        .iter()
        .filter(|item| item.result.is_ok())
        .count();
    if brought_mods > 0 {
        came.push(match brought_mods {
            1 => "1 mod".to_owned(),
            count => format!("{count} mods"),
        });
    }
    for item in &outcome.mods {
        match &item.result {
            Ok(()) | Err(Failure::Cancelled) => {}
            Err(error) => {
                let reason = failure_reason(&item.source, error, home);
                missed.push(format!("{}: {reason}", item.name));
            }
        }
    }
    if outcome.left_out > 0 {
        notes.push(words::move_in_left_out(outcome.left_out));
    }
    let line = if came.is_empty() {
        if outcome.cancelled {
            words::MOVE_IN_CANCELLED.to_owned()
        } else {
            words::MOVE_IN_NOTHING_CAME.to_owned()
        }
    } else {
        if outcome.cancelled {
            notes.push(words::MOVE_IN_CANCELLED.to_owned());
        }
        format!("Brought over: {}.", came.join(", "))
    };
    let dropped = missed.len().saturating_sub(MOST_LINES) + notes.len().saturating_sub(MOST_LINES);
    missed.truncate(MOST_LINES);
    notes.truncate(MOST_LINES);
    if dropped > 0 {
        // PLACEHOLDER(copy)
        notes.push(format!("{dropped} more are not shown."));
    }
    MoveInResult {
        line,
        notes,
        missed,
        clean_up: outcome.brought() && clean_up_offered(),
    }
}
