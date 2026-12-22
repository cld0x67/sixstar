//! The worker owns the settings. A disk job returns a proposed choice, never a settings snapshot
//! to write over newer choices. A question carries both its view generation and the receipt.

use std::path::PathBuf;
use std::sync::Arc;
use std::thread;

use super::{Message, Worker, deliver, words};
use crate::engine::hardware::Card;
use crate::engine::saves::{Backup, Build, Error, Interrupted, Inventory, Kind, Recovery, Saves};
use crate::engine::setup::Files;
use crate::engine::state::{DataFolder, Settings};
use crate::engine::update::Updates;
use crate::engine::{builds, find};
use crate::ui::{BackupRow, Page, SaveAction, SaveState, SavesPage, Stage};

// PLACEHOLDER(copy): progress and recovery messages on Saves and Play.
pub(super) const BACKED_UP: &str = "Saves backed up!";
const BUSY: &str = "A game or save operation is still running.";
const CHANGED: &str = "The saves changed. Choose the backup again.";
const MISSING: &str =
    "Separate saves are missing. Open Saves to restore a backup or use shared saves.";
const NOT_SAVED: &str = "Couldn't save this choice. Try again.";
const RECOVERED: &str = "A save operation was interrupted. Check your saves before playing.";

pub(super) fn problem(error: &Error) -> &'static str {
    // PLACEHOLDER(copy): distinguish a committed restore from a verified rollback.
    match error.interrupted() {
        Some(Interrupted::Cleanup) => return "Saves restored. Retry to finish cleanup.",
        Some(Interrupted::RolledBack) => {
            return "Restore failed. Your previous saves are unchanged.";
        }
        None => {}
    }
    // PLACEHOLDER(copy): one remedy for each refusal.
    match error {
        Error::Busy => BUSY,
        Error::Changed => CHANGED,
        Error::Missing => MISSING,
        Error::Empty => "No progress yet. Save in the game first.",
        Error::Integrity => "The backup doesn't match its files. Choose another backup.",
        Error::Recovery => "Couldn't recover the interrupted restore. Keep the save folder intact.",
        Error::Config(_) | Error::NotChosen => "Choose the game folder and exe on Play again.",
        Error::Unsafe => "Remove links and special files from the save folder first.",
        Error::File(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded
            ) =>
        {
            "Not enough room for the backup. Free up space and try again."
        }
        Error::File(_) => "Couldn't access the save files. Check the folder permissions.",
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Context {
    data: PathBuf,
    folder: PathBuf,
    exe: PathBuf,
    build: Option<String>,
}

#[derive(Default)]
pub(super) struct Work {
    context: Option<Context>,
    request: u64,
    title: Option<u32>,
    reading: bool,
    writing: bool,
    refresh: bool,
    blocked: Option<String>,
    notice: Option<String>,
    backups: Vec<Backup>,
    pending: Vec<(u64, DataFolder, thread::JoinHandle<()>)>,
    game: Option<(Context, u32)>,
}

pub(super) struct Answer {
    result: Result<(Saves, Inventory), Error>,
    title: Option<u32>,
    choice: bool,
    notice: Option<String>,
}

struct Job {
    data: DataFolder,
    settings: Settings,
    updates: Option<Arc<Updates>>,
    card: Option<Card>,
    title: Option<u32>,
    action: SaveAction,
    backup: Option<Backup>,
}

impl Job {
    fn run(self) -> Answer {
        let mut notice = None;
        let opened = Saves::open(self.data.clone(), &self.settings);
        let title = opened.as_ref().ok().map(Saves::id);
        Answer {
            result: opened.and_then(|saves| self.execute(saves, &mut notice)),
            title,
            choice: matches!(self.action, SaveAction::Private(_)),
            notice,
        }
    }

    fn manual_build(&self) -> Build {
        // PLACEHOLDER(copy): removing a build must not disable backups or reuse its old version.
        let unknown = "unknown";
        let Some(id) = &self.settings.build else {
            return self
                .updates
                .as_ref()
                .and_then(|updates| {
                    let files =
                        Files::for_start(updates, self.card.as_ref(), &self.settings.proton)
                            .ok()?;
                    crate::engine::fetch::is_complete(self.data.path(), &files.larp)
                        .then(|| Build::chosen(&files, updates))
                })
                .unwrap_or_else(|| Build::official(unknown));
        };
        let listed = self.updates.as_ref().and_then(|updates| {
            updates.with_lists(|lists| {
                lists
                    .current()
                    .builds
                    .iter()
                    .find(|build| build.id == *id)
                    .cloned()
            })
        });
        let installed = listed
            .as_ref()
            .and_then(|build| builds::installed(self.data.path(), build));
        Build {
            id: Some(id.clone()),
            name: listed.map_or_else(|| id.clone(), |build| build.name),
            version: installed.map_or_else(|| unknown.into(), |build| build.version),
        }
    }

    fn execute(
        &self,
        mut saves: Saves,
        notice: &mut Option<String>,
    ) -> Result<(Saves, Inventory), Error> {
        // Even a refresh can consume a recovery decision. Leave it for the right inventory.
        if self.title != Some(saves.id())
            && (self.title.is_some() || !matches!(self.action, SaveAction::Refresh))
        {
            return Err(Error::Changed);
        }
        match &self.action {
            SaveAction::Private(true) => saves = saves.separate()?,
            SaveAction::Private(false) => saves = saves.shared(),
            SaveAction::Backup => {
                let backup = saves.backup(&self.manual_build(), Kind::Manual)?;
                *notice = Some(if backup.is_some() {
                    BACKED_UP.into()
                } else {
                    problem(&Error::Empty).into()
                });
            }
            SaveAction::Restore(_) => {
                saves.restore(self.backup.as_ref().ok_or(Error::Changed)?)?;
                // PLACEHOLDER(copy): verified restore.
                *notice = Some("Saves restored!".into());
            }
            SaveAction::Refresh => {}
            SaveAction::Automatic(_) => return Err(Error::Changed),
        }
        let inventory = saves.inspect()?;
        Ok((saves, inventory))
    }
}

impl Worker {
    fn save_context(&self) -> Option<Context> {
        let (judged, Ok(())) = self.judged.as_ref()? else {
            return None;
        };
        Some(Context {
            data: judged.data_folder.clone(),
            folder: judged.game_folder.clone(),
            exe: judged.game_exe.clone(),
            build: self.more.build.clone(),
        })
    }

    pub(super) fn refresh_saves(&mut self) {
        self.saves.refresh = true;
    }

    fn reset_saves(&mut self, context: Option<Context>) {
        if self.saves.context.is_some() {
            self.after = None;
        }
        self.saves = Work {
            context,
            request: self.saves.request.wrapping_add(1),
            refresh: true,
            pending: std::mem::take(&mut self.saves.pending),
            game: self.saves.game.take(),
            ..Work::default()
        };
        self.screen.saves = SavesPage::default();
    }

    pub(super) fn current_saves(&mut self) -> bool {
        let context = self.save_context();
        let current = self.saves.title.is_none_or(|title| {
            context.as_ref().is_some_and(|shown| {
                find::title_id(&shown.folder).ok() == Some(title)
                    && self.state.as_mut().is_some_and(|state| {
                        state.judge().is_ok_and(|data| data.save_turn().is_ok())
                    })
            })
        });
        if current && self.saves.context == context {
            return true;
        }
        self.reset_saves(context);
        false
    }

    pub(super) fn held_data(&self, chosen: &std::path::Path) -> Option<&DataFolder> {
        self.job
            .iter()
            .map(|job| &job.data)
            .chain(self.saves.pending.iter().map(|(_, data, _)| data))
            .find(|data| data.is_at(chosen))
    }

    pub(super) fn finish_saves(&mut self) {
        for (_, _, thread) in self.saves.pending.drain(..) {
            if let Err(panic) = thread.join() {
                std::panic::resume_unwind(panic);
            }
        }
    }

    pub(super) fn show_saves(&mut self) {
        let context = self.save_context();
        if self.saves.context != context {
            self.reset_saves(context);
        }
        self.screen.saves.automatic = self.more.automatic_backups;
        self.screen.saves.request = self.saves.request;
        self.screen.saves.build = self.more.build.as_deref().map_or_else(
            || words::OFFICIAL_BUILD.to_owned(),
            |id| self.build_name(id),
        );
        if self.job.is_some() {
            self.screen.saves.state = SaveState::Playing;
            self.screen.saves.notice = None;
            self.saves.refresh = true;
        } else if self.saves.context.is_none() {
            self.screen.saves.state = SaveState::ChooseGame;
        } else if self.saves.refresh && !self.saves.writing && !self.saves.reading {
            let Some(context) = self.saves.context.as_ref() else {
                return;
            };
            if self.held_data(&context.data).is_some() {
                self.screen.saves.state = SaveState::Working;
                return;
            }
            // A new folder has nothing to recover. Leave the first start and its build checks
            // alone until the page actually asks for the inventory.
            let unplayed = !self.more.has_private_saves(&context.data)
                && context
                    .data
                    .join("save-store")
                    .symlink_metadata()
                    .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound);
            if self.screen.page != Page::Saves && (unplayed || self.screen.close) {
                self.saves.blocked = None;
                self.screen.saves.state = SaveState::Reading;
            } else {
                self.start_saves(SaveAction::Refresh);
            }
        }
    }

    pub(super) fn save_stage(&self) -> Option<Stage> {
        if self.saves.writing || self.screen.saves.state == SaveState::Working {
            return Some(Stage::Blocked(BUSY.into()));
        }
        if self.saves.reading {
            return Some(Stage::Checking);
        }
        self.saves.blocked.clone().map(Stage::Blocked)
    }

    pub(super) fn save_action(&mut self, request: u64, action: SaveAction) {
        if self.screen.page != Page::Saves || request != self.saves.request {
            return;
        }
        if self.job.is_some()
            || self.saves.reading
            || self.saves.writing
            || self.screen.saves.state == SaveState::Working
        {
            self.screen.saves.notice = Some(BUSY.into());
            return;
        }
        let enabled = match action {
            SaveAction::Refresh => true,
            SaveAction::Automatic(_) if self.screen.saves.state == SaveState::ChooseGame => true,
            SaveAction::Backup => self.screen.saves.state == SaveState::Ready,
            SaveAction::Private(_) | SaveAction::Restore(_) | SaveAction::Automatic(_) => {
                matches!(
                    self.screen.saves.state,
                    SaveState::Ready | SaveState::Missing
                )
            }
        };
        if !enabled || !self.current_saves() {
            return;
        }
        self.saves.notice = None;
        self.screen.saves.notice = None;
        if let SaveAction::Automatic(on) = action {
            let Some(state) = self.state.as_mut() else {
                self.screen.saves.notice = Some(NOT_SAVED.into());
                return;
            };
            let old = state.settings().automatic_backups;
            state.settings_mut().automatic_backups = on;
            if let Err(error) = state.save() {
                state.settings_mut().automatic_backups = old;
                self.log("saving the backup switch", &error);
                self.screen.saves.notice = Some(NOT_SAVED.into());
            } else {
                self.more.automatic_backups = on;
                self.saves.request = self.saves.request.wrapping_add(1);
            }
            return;
        }
        self.start_saves(action);
    }

    fn start_saves(&mut self, action: SaveAction) {
        let Some(state) = self.state.as_mut() else {
            return;
        };
        let data = match state.judge() {
            Ok(data) => data,
            Err(error) => {
                self.saves_failed(words::start_error(&error, self.parts.home.as_deref()));
                return;
            }
        };
        let backup = match &action {
            SaveAction::Restore(id) => self
                .saves
                .backups
                .iter()
                .find(|row| row.identity() == *id)
                .cloned(),
            _ => None,
        };
        let read = matches!(action, SaveAction::Refresh);
        let job = Job {
            data: data.clone(),
            settings: state.settings().clone(),
            title: self.saves.title,
            updates: self.updates.clone(),
            card: self.known_card.clone(),
            action,
            backup,
        };
        self.saves.refresh = false;
        self.saves.reading = read;
        self.saves.writing = !read;
        self.saves.request = self.saves.request.wrapping_add(1);
        let number = self.saves.request;
        self.screen.saves.request = number;
        self.screen.saves.state = if read {
            SaveState::Reading
        } else {
            SaveState::Working
        };
        self.screen.saves.notice = None;
        let sender = self.sender.clone();
        match thread::Builder::new().name("saves".into()).spawn(move || {
            deliver(&sender, Message::Saves(number, Box::new(job.run())));
        }) {
            Ok(thread) => self.saves.pending.push((number, data, thread)),
            Err(error) => {
                self.log("the saves thread", &error);
                self.saves_failed(words::FAULT.to_owned());
            }
        }
    }

    fn saves_failed(&mut self, reason: String) {
        self.saves.reading = false;
        self.saves.writing = false;
        self.saves.refresh = false;
        self.saves.notice = None;
        self.saves.blocked = Some(reason.clone());
        self.screen.saves.state = SaveState::Failed;
        self.screen.saves.notice = Some(reason);
    }

    pub(super) fn saves_answered(&mut self, number: u64, answer: Answer) {
        let Some(at) = self.saves.pending.iter().position(|job| job.0 == number) else {
            return;
        };
        let (_, data, thread) = self.saves.pending.swap_remove(at);
        if let Err(panic) = thread.join() {
            std::panic::resume_unwind(panic);
        }
        if number != self.saves.request || self.saves.context != self.save_context() {
            return;
        }
        let Some(context) = &self.saves.context else {
            return;
        };
        if let Err(error) = data.save_turn() {
            self.reset_saves(self.save_context());
            self.saves_failed(problem(&Error::File(error)).into());
            return;
        }
        let current = find::title_id(&context.folder).ok();
        if answer.title.is_some_and(|id| current != Some(id))
            || self.saves.title.is_some_and(|id| current != Some(id))
            || current.is_some() && matches!(answer.result, Err(Error::Config(_)))
        {
            self.reset_saves(self.save_context());
            return;
        }
        self.saves.title = current;
        let writing = self.saves.writing;
        self.saves.reading = false;
        self.saves.writing = false;
        let (saves, inventory) = match answer.result {
            Ok(value) => value,
            Err(error) => {
                self.log("the saves", &error);
                let reason = problem(&error).to_owned();
                if writing
                    && error.interrupted() != Some(Interrupted::Cleanup)
                    && !matches!(error, Error::Recovery)
                {
                    self.saves.notice = Some(reason);
                    self.refresh_saves();
                } else {
                    self.saves_failed(reason);
                }
                return;
            }
        };
        if answer.choice {
            let Some(state) = self.state.as_mut() else {
                return;
            };
            let mut next = state.settings().clone();
            if let Err(error) = saves.select(&mut next) {
                self.saves.notice = Some(problem(&error).into());
                self.refresh_saves();
                return;
            }
            let previous = std::mem::replace(state.settings_mut(), next);
            if let Err(error) = state.save() {
                *state.settings_mut() = previous;
                self.log("saving the choice of saves", &error);
                self.saves.notice = Some(NOT_SAVED.into());
                self.refresh_saves();
                return;
            }
            self.more.clone_from(state.settings());
        }
        self.saves.blocked = inventory.missing.then(|| MISSING.to_owned());
        self.saves.backups = inventory.backups;
        self.screen.saves.rows = self.saves.backups.iter().map(row).collect();
        self.screen.saves.stored = inventory
            .stored
            .iter()
            .map(|id| {
                if id.is_empty() {
                    words::OFFICIAL_BUILD.to_owned()
                } else {
                    self.build_name(id)
                }
            })
            .collect();
        self.screen.saves.private = saves.is_private();
        self.screen.saves.state = if inventory.missing {
            SaveState::Missing
        } else {
            SaveState::Ready
        };
        if let Some(decision) = inventory.recovery
            && (decision != Recovery::Interrupted || self.saves.notice.is_none())
        {
            // PLACEHOLDER(copy): what survived an interrupted restore.
            let notice = match decision {
                Recovery::Interrupted => RECOVERED,
                Recovery::Restored => "Saves restored! Cleanup finished.",
                Recovery::RolledBack => "Restore interrupted. Your previous saves are unchanged.",
            };
            self.saves.notice = Some(notice.into());
        } else if writing {
            self.saves.notice = answer.notice;
        }
        self.screen.saves.notice.clone_from(&self.saves.notice);
    }

    pub(super) fn starting_game(&mut self, title: u32) -> bool {
        if self.saves.title.is_some_and(|shown| shown != title) {
            self.reset_saves(self.save_context());
            return false;
        }
        self.saves.game = self.save_context().map(|context| (context, title));
        self.saves.notice = None;
        true
    }

    pub(super) fn game_backup(&mut self, notice: Option<String>) -> bool {
        let Some((game, title)) = self.saves.game.take() else {
            return false;
        };
        if self.save_context().as_ref() != Some(&game)
            || self
                .job
                .as_ref()
                .is_none_or(|job| job.data.path() != game.data || job.data.save_turn().is_err())
            || find::title_id(&game.folder).ok() != Some(title)
        {
            self.reset_saves(self.save_context());
            return false;
        }
        self.saves.title = Some(title);
        self.saves.notice = notice;
        true
    }
}

fn row(backup: &Backup) -> BackupRow {
    let build = &backup.build;
    // PLACEHOLDER(copy): what triggered a backup and which set it can restore.
    let kind = match backup.kind {
        Kind::Manual => "Manual",
        Kind::BeforeVersion => "Before",
        Kind::AfterGame => "After playing",
        Kind::Safety => "Before restore",
    };
    BackupRow {
        id: backup.identity(),
        date: backup.date(),
        bytes: backup.bytes,
        detail: format!("{kind} {} {}", build.name, build.version),
        set: if backup.private {
            format!("{} saves", build.name)
        } else {
            "Shared saves".into()
        },
    }
}
