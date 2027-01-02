//! The worker owns the settings. A disk job returns a proposed choice, never a settings snapshot
//! to write over newer choices. A question carries both its view generation and the receipt.

mod sets;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::thread;

use super::place::Agreed;
use super::{Cause, Message, Worker, deliver, words};
use crate::engine::hardware::Card;
use crate::engine::saves::{
    Backup, Build, Destination, Error, Interrupted, Inventory, Kind, NamedSet, OwnSet, Recovery,
    Saves, SetError, Source,
};
use crate::engine::state::{DataFolder, Settings};
use crate::engine::update::Updates;
use crate::engine::{builds, find};
use crate::ui::{BackupRow, Choice, Page, SaveAction, SaveState, SavesPage, SetTarget, Stage};
use sets::{JobExtra, Outcome};

/// The sentence a refused save-set operation of the move-in copy says, in the window's words.
pub(super) fn refusal_text(error: &SetError, home: Option<&Path>) -> String {
    sets::refusal(error, None, None, home)
}

pub(super) const BACKED_UP: &str = words::SAVES_BACKED_UP;
pub(super) const BUSY: &str = "A game or save operation is still running.";
pub(super) const CHECKING: &str = "Checking your saves.";
const CHANGED: &str = "The saves changed. Choose the backup again.";
// PLACEHOLDER(copy)
const CHANGING: &str = "Another program is changing your saves. Wait a moment.";
const MISSING: &str =
    "Separate saves are missing. Open Saves to restore a backup or use shared saves.";
const NOT_SAVED: &str = "Couldn't save this choice. Try again.";
const RECOVERED: &str = "A save operation was interrupted. Check your saves before playing.";

pub(super) fn problem(error: &Error) -> &'static str {
    match error.interrupted() {
        Some(Interrupted::Cleanup) => {
            return match error.blocked_by() {
                Some(Error::File(source))
                    if matches!(
                        source.kind(),
                        std::io::ErrorKind::PermissionDenied
                            | std::io::ErrorKind::ReadOnlyFilesystem
                    ) =>
                {
                    "Cleanup is pending because the save folder isn't writable. Press TRY AGAIN on \
                     Saves."
                }
                _ => "Cleanup is pending. Press TRY AGAIN on Saves.",
            };
        }
        Some(Interrupted::RolledBack) => {
            return "Restore failed. Your previous saves are back.";
        }
        None => {}
    }
    match error {
        Error::Busy => BUSY,
        Error::Changed => CHANGED,
        Error::Missing => MISSING,
        Error::Empty => "No progress yet. Save in the game first.",
        Error::Integrity => "The backup doesn't match its files. Choose another backup.",
        Error::Recovery => "Couldn't recover the interrupted restore. Keep the save folder intact.",
        Error::Config(_) => "The game's config can't be read to find the saves.",
        Error::NotChosen => "Choose the game folder and exe on Play again.",
        Error::Unsafe => "Remove links and special files from the save folder first.",
        Error::Removal(_) => {
            "Couldn't remove the save files. Close any program using them or check the folder \
             permissions, then try again."
        }
        Error::Left(_) => {
            "Some save files couldn't be removed and stay in the list. Close any program using \
             them, then try again."
        }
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

/// As [`problem`], where nobody chose a backup.
pub(super) fn problem_in_use(error: &Error) -> &'static str {
    match error {
        Error::Changed => CHANGING,
        error => problem(error),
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
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is a fact of its own that the worker keeps"
)]
pub(super) struct Work {
    context: Option<Context>,
    request: u64,
    /// Requests before this one were dropped by a change of title, build, folder or claim.
    reset: u64,
    pub(super) title: Option<u32>,
    pub(super) reading: bool,
    pub(super) writing: bool,
    refresh: bool,
    /// The last look met another program changing the saves: the next tick looks again.
    retry: bool,
    pub(super) blocked: Option<String>,
    pub(super) notice: Option<String>,
    /// What the last act did, or why a restore failed, while no look at the disk has worked since:
    /// the next one that fails says so before its own reason.
    unlooked: Option<String>,
    backups: Vec<Backup>,
    pending: Vec<(u64, DataFolder, Option<thread::JoinHandle<()>>)>,
    /// What the game under way was started with, and its title unless its saves did not open.
    game: Option<(Context, Option<u32>)>,
    /// The last inventory, as the cards and the actions' receipts read it.
    named: Vec<NamedSet>,
    own: Vec<OwnSet>,
    shared_bytes: u64,
    shared_progress: bool,
    seen: bool,
    naming: Option<sets::Naming>,
    work: Option<sets::Running>,
    question: Option<sets::Ask>,
    typing: Option<sets::Typing>,
    choice: Option<sets::Pending>,
    problems: BTreeMap<String, String>,
    done: BTreeMap<String, String>,
    set_problem: Option<String>,
    open: String,
    open_serial: u32,
}

/// The data folder and the title a game ran with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Played {
    pub(super) data: PathBuf,
    pub(super) title: u32,
}

/// How a game's end belongs to the window now.
pub(super) enum GameEnd {
    /// The same selection and title: the end keeps its saves notice and title.
    Bound,
    /// Only the build or exe changed: the ending shows but the saves view resets without notice.
    EndingOnly,
    /// The title or data folder no longer matches: the ending is dropped.
    Dropped,
}

pub(super) struct Answer {
    /// The act itself, and what the look after it found: that one can fail although the act is
    /// done. For a refresh the look is the act.
    result: Result<Result<(Saves, Inventory), Error>, SetError>,
    title: Option<u32>,
    /// The save set a switch settled on the disk, private or shared, and its title: it counts
    /// although the look after it failed.
    switched: Option<(bool, u32)>,
    notice: Option<String>,
    /// A restore, a switch of the save set or another write into the set in use: the window looks
    /// at larp's files again before Play starts with them. A plain backup changes no file the
    /// start reads.
    moved_files: bool,
    /// The game, build and data folder the job ran for: what its answer settles on the disk stays
    /// theirs whatever the window shows when it arrives.
    context: Option<Context>,
    /// What a save-set operation did, for the cards.
    outcome: Outcome,
    /// The build's own choice a delete ended, and its title.
    ended_own: Option<(Option<String>, u32)>,
    /// The set operation this answer belongs to: its target and card key, for where a refusal
    /// stands, and whether it was one of the save-set operations at all.
    target: Option<SetTarget>,
    card_key: Option<String>,
    set_op: bool,
    restore: bool,
}

struct Job {
    data: DataFolder,
    settings: Settings,
    context: Option<Context>,
    updates: Option<Arc<Updates>>,
    card: Option<Card>,
    title: Option<u32>,
    action: SaveAction,
    backup: Option<Backup>,
    named: Option<NamedSet>,
    build: Option<Build>,
    identity: Option<String>,
    path: Option<PathBuf>,
    confirmed: bool,
    agreed: Agreed,
    target: Option<SetTarget>,
    card_key: Option<String>,
}

impl Job {
    fn run(mut self) -> Answer {
        let mut notice = None;
        let mut switched = None;
        let mut outcome = Outcome::Nothing;
        let mut ended_own = None;
        let opened = Saves::open(self.data.clone(), &self.settings);
        let title = opened.as_ref().ok().map(Saves::id);
        let result = opened.map_err(SetError::from).and_then(|saves| {
            let saves = self.execute(
                saves,
                &mut notice,
                &mut switched,
                &mut outcome,
                &mut ended_own,
            )?;
            // The delete of a build's own set ended its choice, so the build plays another one now.
            let now = if matches!(self.action, SaveAction::Delete(SetTarget::Own { .. })) {
                Saves::open(self.data.clone(), &self.settings)
            } else {
                Ok(saves)
            };
            let look = now.and_then(|saves| {
                let inventory = saves.inspect()?;
                Ok((saves, inventory))
            });
            match look {
                Err(error) if matches!(self.action, SaveAction::Refresh) => Err(error.into()),
                look => Ok(look),
            }
        });
        let moved_files = matches!(
            self.action,
            SaveAction::Private(_)
                | SaveAction::Restore(_)
                | SaveAction::Use(_)
                | SaveAction::Delete(SetTarget::Own { .. })
        );
        let set_op = !matches!(
            self.action,
            SaveAction::Backup
                | SaveAction::Refresh
                | SaveAction::Automatic(_)
                | SaveAction::Private(_)
                | SaveAction::Restore(_)
        );
        Answer {
            result,
            title,
            switched,
            notice,
            moved_files,
            context: self.context,
            outcome,
            ended_own,
            target: self.target,
            card_key: self.card_key,
            set_op,
            restore: matches!(self.action, SaveAction::Restore(_)),
        }
    }

    fn source(&self, target: &SetTarget) -> Result<Source<'_>, SetError> {
        match target {
            SetTarget::Shared => Ok(Source::Shared),
            SetTarget::Own { .. } => Ok(Source::Own(self.build.as_ref().ok_or(Error::Changed)?)),
            SetTarget::Named(_) => Ok(Source::Named(self.named.as_ref().ok_or(Error::Changed)?)),
            SetTarget::Backup(_) => Ok(Source::Backup(self.backup.as_ref().ok_or(Error::Changed)?)),
        }
    }

    fn manual_build(&self) -> Build {
        // Removing a build must not disable backups or reuse its old version.
        let Some(id) = &self.settings.build else {
            if let Some(updates) = &self.updates
                && let Ok(files) = crate::engine::builds::start_files(
                    updates,
                    self.card.as_ref(),
                    &self.settings,
                    self.data.path(),
                )
            {
                #[cfg(target_os = "linux")]
                let complete = files.build.is_some()
                    || crate::engine::fetch::is_complete(self.data.path(), &files.larp);
                #[cfg(not(target_os = "linux"))]
                let complete = files
                    .larp
                    .as_ref()
                    .is_some_and(|larp| crate::engine::fetch::is_complete(self.data.path(), larp));
                if complete {
                    return Build::chosen(&files, updates);
                }
            }
            // The larp of the person's link is the next start's before it is installed too, so
            // the backup is its own rather than the official larp's.
            if let Some(id) =
                crate::engine::builds::saves_build_id(&self.settings, self.data.path())
            {
                return Build {
                    id: Some(id),
                    name: crate::engine::builds::LARP.to_owned(),
                    version: Build::UNKNOWN.into(),
                    repository: None,
                };
            }
            return Build::official(Build::UNKNOWN);
        };
        if crate::engine::builds::is_own_id(id) {
            let entry = self.settings.own_builds.find_id(id);
            let installed = entry
                .and_then(builds::OwnBuild::build)
                .and_then(|build| builds::installed(self.data.path(), &build));
            return Build {
                id: Some(id.clone()),
                name: builds::LARP.to_owned(),
                version: installed.map_or_else(|| Build::UNKNOWN.into(), |build| build.version),
                repository: None,
            };
        }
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
            version: installed.map_or_else(|| Build::UNKNOWN.into(), |build| build.version),
            repository: None,
        }
    }

    fn execute(
        &mut self,
        mut saves: Saves,
        notice: &mut Option<String>,
        switched: &mut Option<(bool, u32)>,
        outcome: &mut Outcome,
        ended_own: &mut Option<(Option<String>, u32)>,
    ) -> Result<Saves, SetError> {
        // Even a refresh can consume a recovery decision. Leave it for the right inventory.
        if self.title != Some(saves.id())
            && (self.title.is_some() || !matches!(self.action, SaveAction::Refresh))
        {
            return Err(Error::Changed.into());
        }
        match &self.action {
            SaveAction::Private(private) => {
                saves = if *private {
                    saves.separate()?
                } else {
                    saves.shared()
                };
                *switched = Some((*private, saves.id()));
            }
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
                *notice = Some(words::SAVES_RESTORED.into());
            }
            SaveAction::Refresh => {}
            SaveAction::Copy(target) => {
                let source = self.source(target)?;
                *outcome = Outcome::Copied(saves.copy(source, None)?);
            }
            SaveAction::Export(target) => {
                let source = self.source(target)?;
                let path = self.path.as_ref().ok_or(Error::Changed)?;
                let agreed = self.agreed.file(path);
                *outcome = match saves.export(source, path, agreed.as_ref()) {
                    Ok(()) => Outcome::Exported(path.clone()),
                    Err(SetError::DestinationExists { file, .. }) => Outcome::AskExport {
                        target: target.clone(),
                        path: path.clone(),
                        file,
                    },
                    Err(error) => return Err(error),
                };
            }
            SaveAction::Rename(target, name) => {
                let named = self.named.as_ref().ok_or(Error::Changed)?;
                if !matches!(target, SetTarget::Named(_)) {
                    return Err(Error::Changed.into());
                }
                *outcome = Outcome::Renamed(saves.rename(named, name)?);
            }
            SaveAction::Delete(target) => match target {
                SetTarget::Named(_) => {
                    saves.delete_named(self.named.as_ref().ok_or(Error::Changed)?)?;
                    *outcome = Outcome::Deleted;
                }
                SetTarget::Backup(_) => {
                    saves.delete_backup(self.backup.as_ref().ok_or(Error::Changed)?)?;
                    *outcome = Outcome::Deleted;
                }
                SetTarget::Own { .. } => {
                    let build = self.build.as_ref().ok_or(Error::Changed)?;
                    let identity = self.identity.as_deref().unwrap_or_default();
                    let title = saves.id();
                    let mut next = self.settings.clone();
                    let deleted = saves.delete_own_set_at(build, identity, &mut next);
                    if deleted.is_ok() || next != self.settings {
                        *ended_own = Some((build.id.clone(), title));
                    }
                    deleted?;
                    self.settings = next;
                    *outcome = Outcome::Deleted;
                }
                SetTarget::Shared => return Err(Error::Changed.into()),
            },
            SaveAction::Use(target) => {
                if !matches!(target, SetTarget::Named(_)) {
                    return Err(Error::Changed.into());
                }
                let named = self.named.as_ref().ok_or(Error::Changed)?;
                let to = if saves.is_private() {
                    Destination::Own
                } else {
                    Destination::Shared
                };
                let build = self.manual_build();
                if saves.move_named_when(named, to, &build, self.confirmed)? {
                    *notice = Some(words::SAVES_USED.into());
                    *outcome = Outcome::Moved;
                } else {
                    *outcome = Outcome::AskUse {
                        named: named.clone(),
                        destination: to,
                    };
                }
            }
            SaveAction::Import => {
                let path = self.path.as_ref().ok_or(Error::Changed)?;
                *outcome = Outcome::Imported(saves.import(path, None)?);
            }
            SaveAction::ExportPath(_)
            | SaveAction::ExportDialog
            | SaveAction::RenameStart(_)
            | SaveAction::CancelNaming(_)
            | SaveAction::NameEdited(_)
            | SaveAction::Answer(_)
            | SaveAction::ImportFolder
            | SaveAction::ImportPath(_)
            | SaveAction::ImportChoose
            | SaveAction::CancelTyping
            | SaveAction::CancelChoosing
            | SaveAction::OpenSaveGarage
            | SaveAction::Automatic(_) => return Err(Error::Changed.into()),
        }
        Ok(saves)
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
            build: crate::engine::builds::saves_build_id(&self.more, &judged.data_folder),
        })
    }

    /// The name of the build or larp whose separate save set this is: the official larp for the
    /// shared set, a list build by its name, and the larp of a repository link by its host and
    /// owner.
    fn saves_build_label(&self, id: Option<&str>) -> String {
        match id {
            None => words::OFFICIAL_BUILD.to_owned(),
            Some(id) if larp_saves_id(id) => self.saves_repository(id).map_or_else(
                || words::LARP_YOUR_REPOSITORY.to_owned(),
                |repository| crate::engine::builds::own_label(&repository),
            ),
            Some(id) => self.build_name(id),
        }
    }

    pub(super) fn refresh_saves(&mut self) {
        self.saves.refresh = true;
    }

    /// What the game under way was started with.
    pub(super) fn game_played(&self) -> Option<Played> {
        let (context, title) = self.saves.game.as_ref()?;
        Some(Played {
            data: context.data.clone(),
            title: (*title)?,
        })
    }

    /// How the last game ended stays beside Play, whatever the build or exe, until another data
    /// folder is in use or a known game folder has another title. While the folder's slot is empty
    /// or a search fills it, nothing says that it is another game's.
    pub(super) fn forget_other_ending(&mut self) {
        let Some(Played { data, title }) =
            self.after.as_ref().and_then(|after| after.played.clone())
        else {
            return;
        };
        let title_of = |folder: &Path| find::title_id(folder).ok();
        let gone = if let Some(now) = self.save_context() {
            now.data != data || title_of(&now.folder) != Some(title) || !self.holds_data_folder()
        } else {
            let folder = self.screen.folder.beneath().path();
            self.state
                .as_ref()
                .is_some_and(|state| state.data_folder() != data)
                || folder.and_then(title_of).is_some_and(|now| now != title)
        };
        if gone {
            self.after = None;
        }
    }

    /// The data folder in use is still the one this launcher claimed, not another drive's at its
    /// path.
    fn holds_data_folder(&mut self) -> bool {
        self.state
            .as_mut()
            .is_some_and(|state| state.judge().is_ok_and(|data| data.save_turn().is_ok()))
    }

    /// Only another build or exe of the same title in the same data folder is picked now: a Play
    /// that failed may still say so.
    fn same_title_and_folder(&self, now: Option<&Context>) -> bool {
        let (Some(before), Some(now)) = (&self.saves.context, now) else {
            return false;
        };
        before != now
            && before.data == now.data
            && self
                .saves
                .title
                .map_or(before.folder == now.folder, |title| {
                    find::title_id(&now.folder).ok() == Some(title)
                })
    }

    fn reset_saves(&mut self, context: Option<Context>) {
        let failed = self
            .after
            .as_ref()
            .is_some_and(|after| after.failure.is_some());
        if failed && self.saves.context.is_some() && !self.same_title_and_folder(context.as_ref()) {
            self.after = None;
        }
        self.forget_other_ending();
        let request = self.saves.request.wrapping_add(1);
        self.saves = Work {
            context,
            request,
            reset: request,
            refresh: true,
            pending: std::mem::take(&mut self.saves.pending),
            game: self.saves.game.take(),
            ..Work::default()
        };
        self.screen.saves = SavesPage {
            answers: self.screen.saves.answers,
            ..SavesPage::default()
        };
    }

    pub(super) fn current_saves(&mut self) -> bool {
        let context = self.save_context();
        let current = self.saves.title.is_none_or(|title| {
            context.as_ref().is_some_and(|shown| {
                find::title_id(&shown.folder).ok() == Some(title) && self.holds_data_folder()
            })
        });
        if current && self.saves.context == context {
            return true;
        }
        self.reset_saves(context);
        false
    }

    /// The data folder `chosen`, where work of this window still holds it.
    pub(super) fn held_data(&self, chosen: &Path) -> Option<&DataFolder> {
        self.job
            .iter()
            .map(|job| &job.data)
            .chain(self.build_work_data())
            .chain(self.saves.pending.iter().map(|(_, data, _)| data))
            .find(|data| data.is_at(chosen))
    }

    /// Joins every saves job under way, keeping each pending until its answer is taken.
    pub(super) fn finish_saves(&mut self) {
        for (_, _, thread) in &mut self.saves.pending {
            if let Some(thread) = thread.take()
                && let Err(panic) = thread.join()
            {
                std::panic::resume_unwind(panic);
            }
        }
    }

    /// The window closed with saves work under way: waits for each job, takes its answer and
    /// applies it, so a switch of the save set the person asked for is finished instead of half
    /// done.
    pub(super) fn finish_saves_on_close(&mut self, receiver: &mpsc::Receiver<Message>) {
        let mut waiting: Vec<(u64, DataFolder)> = std::mem::take(&mut self.saves.pending)
            .into_iter()
            .map(|(number, data, _)| (number, data))
            .collect();
        while !waiting.is_empty() {
            match receiver.recv() {
                Ok(Message::Saves(number, answer)) => {
                    if let Some(at) = waiting.iter().position(|(pending, _)| *pending == number) {
                        let (_, data) = waiting.swap_remove(at);
                        self.take_saves_answer(number, &data, *answer);
                    }
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
    }

    pub(super) fn show_saves(&mut self) {
        let context = self.save_context();
        if self.saves.context != context {
            self.reset_saves(context);
        } else if context.is_none() {
            // Neither a folder that fills its slot alone nor another data folder makes a context.
            self.forget_other_ending();
        }
        if self.screen.page != Page::Saves {
            sets::leave_page(&mut self.saves);
        }
        if self.saves.choice.is_none() {
            // The person gave the wait up, or left the page or the saves it was for.
            self.give_up_window(|choice| {
                matches!(
                    choice,
                    Choice::SaveSet { .. } | Choice::SaveArchive | Choice::SaveFolder
                )
            });
        }
        self.screen.saves.automatic = self.more.automatic_backups;
        self.screen.saves.request = self.saves.request;
        let current_set = self
            .data_folder()
            .and_then(|data| crate::engine::builds::saves_build_id(&self.more, &data));
        self.screen.saves.build = self.saves_build_label(current_set.as_deref());
        self.rebuild_saves_page();
        let playing = matches!(
            &self.job,
            Some(job) if job.kind == super::play::Kind::Game && job.started.is_some()
        );
        let busy = self.job.is_some();
        // A change of the mods holds the game's lock, which every look at the saves takes too.
        #[cfg(any(target_os = "linux", windows))]
        let busy = busy || self.changing_mod();
        let was = self.screen.saves.state.clone();
        if playing {
            if was != SaveState::Playing {
                self.screen.saves.notice = None;
            }
            self.screen.saves.state = SaveState::Playing;
            self.saves.refresh = true;
            self.clear_save_boxes();
            self.rebuild_saves_page();
        } else if busy {
            if was != SaveState::Busy {
                self.screen.saves.notice = None;
            }
            self.screen.saves.state = SaveState::Busy;
            self.saves.refresh = true;
            self.clear_save_boxes();
            self.rebuild_saves_page();
        } else if let Some(why) = self.folder_refusal() {
            let unavailable = SaveState::Unavailable(why);
            if was != unavailable {
                self.screen.saves.notice = None;
            }
            self.screen.saves.state = unavailable;
            self.clear_save_boxes();
            self.rebuild_saves_page();
        } else if self.saves.context.is_none() {
            self.screen.saves.state = SaveState::ChooseGame;
            self.clear_save_boxes();
            self.rebuild_saves_page();
        } else if self.saves.refresh && !self.saves.writing && !self.saves.reading {
            let Some(context) = self.saves.context.as_ref() else {
                return;
            };
            let mut pending = self.saves.pending.iter();
            if pending.any(|(_, data, _)| data.is_at(&context.data)) {
                self.screen.saves.state = SaveState::Working;
                return;
            }
            // A window of the desktop or a question still waits for its answer, so the list holds
            // until then; a typed path box and a card's name box keep their place across a refresh.
            if self.unanswered().is_some() {
                return;
            }
            // On the Mods page the read waits until the person leaves it: their click must not find
            // the lock taken.
            let on_mods = self.screen.page == Page::Mods;
            // A new folder has nothing to recover. Leave the first start and its build checks
            // alone until the page actually asks for the inventory, or the saves refused a Play:
            // then only a look tells when they no longer do.
            let refused =
                self.saves.blocked.is_some() || matches!(self.failed_on(), Some(Cause::Saves));
            let unplayed = !refused
                && !self.more.has_private_saves(&context.data)
                && context
                    .data
                    .join("save-store")
                    .symlink_metadata()
                    .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound);
            if self.screen.page != Page::Saves && (unplayed || on_mods || self.screen.close) {
                self.saves.blocked = None;
                self.screen.saves.state = SaveState::Reading;
            } else {
                self.start_saves(SaveAction::Refresh);
            }
        }
    }

    /// Why a change of the mods waits: a look at the saves or a change of them holds the game's
    /// lock.
    #[cfg(any(target_os = "linux", windows))]
    pub(super) fn save_work(&self) -> Option<String> {
        if self.saves.writing || self.screen.saves.state == SaveState::Working {
            return Some(BUSY.to_owned());
        }
        self.saves.reading.then(|| CHECKING.to_owned())
    }

    pub(super) fn save_stage(&self) -> Option<Stage> {
        if self.saves.writing || self.screen.saves.state == SaveState::Working {
            return Some(Stage::Blocked(BUSY.into()));
        }
        if self.saves.reading {
            return Some(Stage::CheckingSaves);
        }
        self.saves.blocked.clone().map(Stage::Blocked)
    }

    /// Looks at the saves again after another program changed them during the last look.
    pub(super) fn retry_changed_saves(&mut self) {
        if self.saves.retry {
            self.refresh_saves();
            self.show_saves();
        }
    }

    pub(super) fn save_action(&mut self, request: u64, action: SaveAction) {
        if self.screen.page != Page::Saves {
            return;
        }
        if action == SaveAction::OpenSaveGarage {
            self.open_save_garage();
            return;
        }
        if action == SaveAction::CancelChoosing {
            self.saves.choice = None;
            return;
        }
        if request != self.saves.request {
            // A click from a list that changed after a reset belongs to the old title, build or
            // folder and stays silent; one from the same window gets its sentence.
            if request >= self.saves.reset {
                let why = if matches!(
                    &action,
                    SaveAction::Refresh
                        | SaveAction::Automatic(_)
                        | SaveAction::Backup
                        | SaveAction::Private(_)
                        | SaveAction::Restore(_)
                ) {
                    CHANGED
                } else {
                    sets::CHANGED_SET
                };
                self.saves.notice = Some(why.to_owned());
                self.refuse_saves(why.to_owned());
            }
            return;
        }
        if self.job.is_some()
            || self.saves.reading
            || self.saves.writing
            || matches!(
                self.screen.saves.state,
                SaveState::Working | SaveState::Busy
            )
        {
            self.refuse_saves(BUSY.to_owned());
            return;
        }
        if !matches!(
            action,
            SaveAction::Refresh
                | SaveAction::Automatic(_)
                | SaveAction::Backup
                | SaveAction::Private(_)
                | SaveAction::Restore(_)
        ) {
            self.set_action(action);
            return;
        }
        if let Some(why) = self.unanswered() {
            self.refuse_saves(why.to_owned());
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
            _ => false,
        };
        if !enabled {
            let blocked = self.saves.blocked.clone();
            self.refuse_saves(blocked.unwrap_or_else(|| "The saves aren't ready yet.".to_owned()));
            return;
        }
        if !self.current_saves() {
            return;
        }
        self.saves.notice = None;
        self.screen.saves.notice = None;
        if let SaveAction::Automatic(on) = action {
            let Some(state) = self.state.as_mut() else {
                self.refuse_saves(NOT_SAVED.to_owned());
                return;
            };
            let old = state.settings().automatic_backups;
            state.settings_mut().automatic_backups = on;
            if let Err(error) = state.save() {
                state.settings_mut().automatic_backups = old;
                self.log("saving the backup switch", &error);
                self.refuse_saves(NOT_SAVED.to_owned());
            } else {
                self.more.automatic_backups = on;
                self.saves.request = self.saves.request.wrapping_add(1);
            }
            return;
        }
        self.start_saves(action);
        if self.screen.saves.state == SaveState::Failed {
            self.count_answer();
        }
    }

    /// Says on the page why nothing comes of what the person pressed.
    fn refuse_saves(&mut self, why: String) {
        self.screen.saves.notice = Some(why);
        self.count_answer();
    }

    /// A press on the Save Garage link: opens its page in the browser on a thread of its own so
    /// that nothing waits on it, and says where to go by hand when no browser opened.
    fn open_save_garage(&mut self) {
        let open_browser = Arc::clone(&self.parts.open_browser);
        let log = Arc::clone(&self.parts.log);
        let sender = self.sender.clone();
        let started = thread::Builder::new()
            .name("save garage".into())
            .spawn(move || {
                let opened = open_browser(words::SAVE_GARAGE_URL);
                if let Err(error) = &opened {
                    log(&format!("opening {}: {error}", words::SAVE_GARAGE_URL));
                }
                deliver(&sender, Message::SaveGarageOpened(opened.is_ok()));
            });
        if let Err(error) = started {
            self.log("the Save Garage link thread", &error);
        }
    }

    /// The browser's answer to the Save Garage link: says where to go by hand when none opened.
    pub(super) fn save_garage_opened(&mut self, opened: bool) {
        if !opened {
            self.refuse_saves(words::save_garage_failed());
        }
    }

    /// What the person pressed on the page is answered, which brings the answer into view.
    fn count_answer(&mut self) {
        self.screen.saves.answers = self.screen.saves.answers.wrapping_add(1);
    }

    fn start_saves(&mut self, action: SaveAction) {
        let backup = match &action {
            SaveAction::Restore(id) => self
                .saves
                .backups
                .iter()
                .find(|row| row.identity() == *id)
                .cloned(),
            _ => None,
        };
        self.launch_save(
            action,
            JobExtra {
                backup,
                ..JobExtra::default()
            },
        );
    }

    fn launch_save(&mut self, action: SaveAction, extra: JobExtra) {
        let working = self.saves.reading || self.saves.writing;
        if let Some(why) = working.then_some(BUSY).or_else(|| self.unanswered()) {
            self.refuse_saves(why.to_owned());
            return;
        }
        let context = self.saves.context.clone();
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
        let read = matches!(action, SaveAction::Refresh);
        let job = Job {
            data: data.clone(),
            settings: state.settings().clone(),
            context,
            title: self.saves.title,
            updates: self.updates.clone(),
            card: self.known_card.clone(),
            action,
            backup: extra.backup,
            named: extra.named,
            build: extra.build,
            identity: extra.identity,
            path: extra.path,
            confirmed: extra.confirmed,
            agreed: extra.agreed,
            target: extra.target,
            card_key: extra.card_key,
        };
        self.saves.refresh = false;
        self.saves.retry = false;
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
            Ok(thread) => self.saves.pending.push((number, data, Some(thread))),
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
        self.screen.saves.notice = Some(match self.saves.unlooked.take() {
            Some(done) if done != reason => format!("{done} {reason}"),
            _ => reason,
        });
    }

    pub(super) fn saves_answered(&mut self, number: u64, answer: Answer) {
        let Some(at) = self.saves.pending.iter().position(|job| job.0 == number) else {
            return;
        };
        let (_, data, thread) = self.saves.pending.swap_remove(at);
        if let Some(thread) = thread
            && let Err(panic) = thread.join()
        {
            std::panic::resume_unwind(panic);
        }
        self.take_saves_answer(number, &data, answer);
    }

    /// Applies the answer of the job `number` for `data` once its thread ended.
    fn take_saves_answer(&mut self, number: u64, data: &DataFolder, answer: Answer) {
        let Answer {
            result,
            title,
            switched,
            notice: answer_notice,
            moved_files,
            context: answer_context,
            outcome,
            ended_own,
            target,
            card_key,
            set_op,
            restore,
        } = answer;
        let current = number == self.saves.request && self.saves.context == self.save_context();
        // A restore can have changed the files although it failed, and a later look can finish it.
        let recovered = matches!(&result, Ok(Ok((_, inventory))) if inventory.recovery.is_some());
        let moved_files = moved_files || recovered;
        // What a switch settled on the disk is the choice for the game, build and data folder it
        // ran for, whatever the look after it says and the window shows by now.
        let is_recorded = switched.is_none_or(|(private, title)| {
            self.remember_saves_choice(private, title, data, answer_context.as_ref())
        });
        // A deleted build's own set ended its choice on the disk whatever the window shows now or
        // whether the look after it failed; the settings record it before anything is shown.
        let ended = ended_own
            .as_ref()
            .map(|(build, title)| self.remember_ended_choice(build.as_deref(), *title, data));
        if !current {
            if moved_files {
                self.files_moved();
            }
            return;
        }
        if self.saves.writing {
            self.count_answer();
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
        if title.is_some_and(|id| current != Some(id))
            || self.saves.title.is_some_and(|id| current != Some(id))
            || current.is_some()
                && matches!(
                    &result,
                    Err(SetError::Saves(Error::Config(_))) | Ok(Err(Error::Config(_)))
                )
        {
            self.reset_saves(self.save_context());
            return;
        }
        self.saves.title = current;
        self.forget_other_ending();
        let writing = self.saves.writing;
        if moved_files {
            // Restored or moved files can hold other settings than the record.
            self.files_moved();
        }
        self.saves.reading = false;
        self.saves.writing = false;
        let title_id = title.or(self.saves.title);
        let look = match result {
            Ok(look) => look,
            Err(error) => {
                self.log("the saves", &error);
                if set_op {
                    let recovery = matches!(&error, SetError::Saves(Error::Recovery));
                    let folder = sets::target_folder(
                        &self.saves,
                        if recovery { None } else { target.as_ref() },
                        title_id,
                        self.data_folder().as_deref(),
                    );
                    let reason = sets::refusal(
                        &error,
                        folder.as_deref(),
                        target.as_ref(),
                        self.parts.home.as_deref(),
                    );
                    self.settle_set_failure(card_key.as_deref(), reason, &error);
                    return;
                }
                let error_ref = match &error {
                    SetError::Saves(error) => Some(error),
                    _ => None,
                };
                let reason = match error_ref {
                    Some(error) if restore => problem(error).to_owned(),
                    Some(error) => problem_in_use(error).to_owned(),
                    None => sets::refusal(&error, None, None, self.parts.home.as_deref()),
                };
                let interrupted = error_ref.and_then(Error::interrupted);
                let recovery = matches!(error_ref, Some(Error::Recovery));
                let busy = matches!(error_ref, Some(Error::Busy));
                if writing && interrupted != Some(Interrupted::Cleanup) && !recovery {
                    if restore {
                        self.saves.unlooked = Some(reason.clone());
                    }
                    self.saves.notice = Some(reason);
                    self.refresh_saves();
                } else if matches!(error_ref, Some(Error::Changed)) {
                    // The sentence of the act before it stays, however often the look is made again.
                    self.saves.retry = true;
                    self.saves.blocked = None;
                    self.saves.notice.clone_from(&self.saves.unlooked);
                    self.screen.saves.state = SaveState::Failed;
                    self.screen.saves.notice = self.saves.notice.clone().or(Some(reason));
                } else {
                    self.saves_failed(reason);
                    // Nothing tells the window when that lock is free, and Play asks for it anew.
                    if busy {
                        self.saves.blocked = None;
                    }
                }
                return;
            }
        };
        if !is_recorded || ended == Some(false) {
            self.saves.work = None;
            if ended == Some(false) {
                self.saves.notice = Some(NOT_SAVED.into());
                self.screen.saves.notice = Some(NOT_SAVED.into());
            }
            // The page goes on showing the set the settings name, and why.
            self.refresh_saves();
            return;
        }
        let (saves, inventory) = match look {
            Ok(found) => found,
            Err(error) => {
                self.log("the look at the saves after a change of them", &error);
                self.keep_outcome(&outcome, target.as_ref());
                if let (Some(data), Some(title)) = (self.data_folder(), title_id) {
                    let build = builds::saves_build_id(&self.more, &data);
                    self.screen.saves.private =
                        self.more
                            .uses_private_saves_for(&data, title, build.as_deref());
                }
                self.screen.saves.state = SaveState::Ready;
                self.saves.unlooked.clone_from(&answer_notice);
                self.saves.notice = answer_notice;
                self.screen.saves.notice.clone_from(&self.saves.notice);
                self.settle_outcome(outcome, card_key.as_deref());
                self.refresh_saves();
                return;
            }
        };
        self.saves.unlooked = None;
        self.apply_inventory(&inventory);
        self.saves.blocked = inventory.missing.then(|| MISSING.to_owned());
        self.screen.saves.progress = inventory.progress;
        self.saves.backups = inventory.backups;
        self.screen.saves.rows = self.backup_rows();
        self.screen.saves.stored = inventory
            .stored
            .iter()
            .map(|id| {
                if id.is_empty() {
                    words::OFFICIAL_BUILD.to_owned()
                } else {
                    self.saves_build_label(Some(id))
                }
            })
            .collect();
        self.screen.saves.private = saves.is_private();
        self.screen.saves.state = if inventory.missing {
            SaveState::Missing
        } else {
            SaveState::Ready
        };
        if answer_notice.as_deref() == Some(BACKED_UP)
            && let Some(after) = &mut self.after
        {
            after.no_backup = None;
        }
        if let Some(decision) = inventory.recovery
            && (decision != Recovery::Interrupted || self.saves.notice.is_none())
        {
            let notice = match decision {
                Recovery::Interrupted => RECOVERED,
                Recovery::Restored => words::SAVES_RESTORED,
                Recovery::RolledBack => "Restore interrupted. Your previous saves are back.",
            };
            self.saves.notice = Some(notice.into());
        } else if writing {
            self.saves.notice = answer_notice;
        }
        self.screen.saves.notice.clone_from(&self.saves.notice);
        self.settle_outcome(outcome, card_key.as_deref());
    }

    /// Records in the settings that a deleted build's own set ends the build's separate choice.
    fn remember_ended_choice(
        &mut self,
        build: Option<&str>,
        title: u32,
        data: &DataFolder,
    ) -> bool {
        let Some(state) = self.state.as_mut() else {
            return false;
        };
        let previous = state.settings().clone();
        let mut next = previous.clone();
        next.end_private_saves(data.path(), title, build);
        *state.settings_mut() = next;
        if let Err(error) = state.save() {
            *state.settings_mut() = previous;
            self.log("saving the ended save set choice", &error);
            return false;
        }
        self.more.clone_from(state.settings());
        true
    }

    /// Records in the settings the save set a job settled for the title `title` and the build of
    /// `context` in the data folder `data`, and tells whether they were saved.
    fn remember_saves_choice(
        &mut self,
        private: bool,
        title: u32,
        data: &DataFolder,
        context: Option<&Context>,
    ) -> bool {
        let (Some(context), Some(state)) = (context, self.state.as_mut()) else {
            return false;
        };
        let mut next = state.settings().clone();
        next.choose_saves(data.path(), title, context.build.as_deref(), private);
        let previous = std::mem::replace(state.settings_mut(), next);
        if let Err(error) = state.save() {
            *state.settings_mut() = previous;
            self.log("saving the choice of saves", &error);
            self.saves.notice = Some(NOT_SAVED.into());
            return false;
        }
        self.more.clone_from(state.settings());
        true
    }

    pub(super) fn starting_game(&mut self, title: Option<u32>) -> bool {
        if title.is_some() && self.saves.title.is_some() && title != self.saves.title {
            self.reset_saves(self.save_context());
            return false;
        }
        self.saves.game = self.save_context().map(|context| (context, title));
        self.saves.notice = None;
        true
    }

    pub(super) fn game_backup(&mut self, notice: Option<String>) -> GameEnd {
        let Some((game, title)) = self.saves.game.take() else {
            return GameEnd::Dropped;
        };
        let same_title = find::title_id(&game.folder).ok() == title;
        let job_ok = self
            .job
            .as_ref()
            .is_some_and(|job| job.data.path() == game.data && job.data.save_turn().is_ok());
        if same_title && job_ok && self.save_context().as_ref() == Some(&game) {
            self.saves.title = title;
            self.saves.notice = notice;
            return GameEnd::Bound;
        }
        self.reset_saves(self.save_context());
        if same_title && job_ok {
            GameEnd::EndingOnly
        } else {
            GameEnd::Dropped
        }
    }

    /// Whether a game job's failure still shows in the window. A changed title drops the old
    /// title's refusal with its saves view; a changed data folder keeps the refusal, which
    /// changes no setting, notice, selection or file of the folder now in use.
    pub(super) fn game_failure(&mut self) -> bool {
        let Some((game, title)) = self.saves.game.take() else {
            return false;
        };
        let bound = self
            .job
            .as_ref()
            .is_some_and(|job| job.data.path() == game.data && job.data.save_turn().is_ok());
        if !bound || title.is_some() && find::title_id(&game.folder).ok() != title {
            self.reset_saves(self.save_context());
            return false;
        }
        if self.save_context().as_ref() == Some(&game) {
            self.saves.title = title;
            self.saves.notice = None;
        } else {
            self.reset_saves(self.save_context());
        }
        true
    }
}

/// `ago`: how long ago it was made.
fn row(backup: &Backup, ago: String) -> BackupRow {
    let build = &backup.build;
    let kind = match backup.kind {
        Kind::Manual => "Manual",
        Kind::BeforeVersion => "Before",
        Kind::AfterGame => "After playing",
        Kind::Safety => "Before restore",
    };
    BackupRow {
        id: backup.identity(),
        date: backup.date(),
        ago,
        bytes: backup.bytes,
        detail: format!("{kind} {}", build.label()),
        set: if backup.private {
            format!("{} saves", build.one_line())
        } else {
            words::SHARED_SAVES.into()
        },
        work: String::new(),
        problem: String::new(),
        done: String::new(),
    }
}

/// Whether `id` is a save set id of a larp from a repository: `larp-<32 hex>`.
fn larp_saves_id(id: &str) -> bool {
    id.strip_prefix("larp-")
        .is_some_and(|hex| hex.len() == 32 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
}
