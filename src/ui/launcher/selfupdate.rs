//! The window's own file: which installation it is, the newer launcher's notice that follows from
//! it, the replacement one click makes, Relaunch, and the first usable state that ends the backup.
//!
//! Relaunch closes the window by the road every close takes. The worker asks beforehand what can
//! be told, then ends as after any [`Message::Quit`] and leaves a [`Relaunch`] behind, which starts
//! the new file once nothing of the worker holds the folders any more.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;

use crate::engine::fetch::Cancel;
#[cfg(any(target_os = "linux", windows))]
use crate::engine::launch::Holder;
use crate::engine::state::{Answering, State};
use crate::engine::update::{
    self, Installation, LauncherOffer, Offer, PackageManager, ReplaceError, ReplaceProgress,
    Replaced, Running, SwapGate, Updates,
};
use crate::ui::screen::{Event, LauncherAction, NewLauncher};
use crate::ui::words::{self, Failure, RelaunchWait};

use super::updates::{Download, LauncherEnd, LauncherTold, news_of, percent_of};
use super::{Log, Message, Worker, deliver};

/// What the window learned of its own file at the start, once `window_started` answered.
pub(super) struct Started {
    running: Running,
    installation: Installation,
}

/// What the window knows of its own launcher file.
#[derive(Default)]
enum Own {
    /// No running file could be told: today's copy into the download folder stays.
    #[default]
    Untold,
    /// The start is looked at beside the window: nothing of the launcher is offered yet.
    Starting,
    /// The running file, as `window_started` left it, and which installation it is: asked once at
    /// the program's start and handed on.
    Ready {
        running: Arc<Running>,
        installation: Installation,
    },
}

/// The replacement under way, and the swap whose end a closing window waits for if it began.
pub(super) struct Replacement {
    pub(super) thread: thread::JoinHandle<()>,
    pub(super) swap: SwapGate,
}

/// What the launcher knows of its own file and of what replaced it.
#[derive(Default)]
pub(super) struct Work {
    /// The window's answering end, which a Relaunch says is closing.
    pub(super) answering: Option<Answering>,
    own: Own,
    /// The running file the start asks `window_started` about.
    starting: Option<Running>,
    /// The offer of the list in use, kept until another list may count.
    offer: Option<LauncherOffer>,
    /// Why the last click on an offer brought nothing, until the next click.
    failure: Option<Failure>,
    /// The replacement under way, whose swap a closing window waits for once it began.
    pub(super) replacing: Option<Replacement>,
    /// The version a replacement put at the running file's path.
    replaced: Option<String>,
    /// Why Relaunch did not start the new file.
    relaunch_failure: Option<Failure>,
    /// Relaunch was pressed while the window read the saves: it goes on once they are read.
    asked: bool,
    /// What starts the new file once this worker has ended.
    leaving: Option<Relaunch>,
    /// The newer launcher's notice, as the page and the line beside Play show it.
    pub(super) notice: Option<NewLauncher>,
    /// Whether the page after the opening was painted.
    page_shown: bool,
    /// Whether `first_usable_state` was called.
    was_usable: bool,
    /// Who holds the data folder outside this window, looked at while Relaunch is on show.
    #[cfg(any(target_os = "linux", windows))]
    held_outside: Option<Holder>,
}

impl Work {
    /// The running file a program starts as: `window_started` and which installation it is are
    /// asked beside the window, before anything of the launcher is offered.
    pub(super) fn of(running: Running) -> Self {
        Self {
            own: Own::Starting,
            starting: Some(running),
            ..Self::default()
        }
    }

    /// The window whose Relaunch did not start the new file goes on.
    pub(super) fn after(stayed: Stayed) -> Self {
        let Stayed {
            running,
            installation,
            version,
            failure,
        } = stayed;
        Self {
            own: Own::Ready {
                running,
                installation,
            },
            replaced: Some(version),
            relaunch_failure: Some(failure),
            ..Self::default()
        }
    }

    /// Whether the new file already lies in the running one's place.
    pub(super) fn is_replaced(&self) -> bool {
        self.replaced.is_some()
    }

    /// The end of a worker that closes for Relaunch.
    pub(super) fn leave(&mut self) -> Option<Relaunch> {
        self.leaving.take()
    }
}

/// What a launcher leaves behind that closed its window for Relaunch.
pub(in crate::ui) struct Relaunch {
    config: PathBuf,
    home: Option<PathBuf>,
    log: Arc<Log>,
    running: Arc<Running>,
    installation: Installation,
    version: String,
}

impl Relaunch {
    /// Starts the new file as a program of its own. The launcher that left this must have ended:
    /// the new program claims the same folders.
    ///
    /// # Errors
    ///
    /// What the same window goes on with when the new file did not start.
    pub(in crate::ui) fn start(self) -> Result<(), Stayed> {
        update::relaunch(&self.config).map_err(|error| {
            (self.log)(&format!("relaunching the new SixStar: {error}"));
            Stayed {
                running: self.running,
                installation: self.installation,
                version: self.version,
                failure: words::relaunch_error(&error, self.home.as_deref()),
            }
        })
    }
}

/// What a window goes on with whose Relaunch did not start the new file.
#[derive(Debug)]
pub(in crate::ui) struct Stayed {
    running: Arc<Running>,
    installation: Installation,
    version: String,
    failure: Failure,
}

/// Whether `event` begins work on the data folder or on the person's files, which a window that is
/// closing would cut off.
fn begins_work(event: &Event) -> bool {
    matches!(
        event,
        Event::Play
            | Event::ResetWindowsFolder
            | Event::OpenWinecfg
            | Event::InstallBuild(..)
            | Event::TryBuild(..)
            | Event::RemoveBuild(..)
            | Event::TakeOffer(..)
            | Event::Mod(_)
            | Event::Saves(..)
            | Event::ClearStorage(_)
            | Event::KeepChanges
            | Event::RestoreChanges
            | Event::GetLauncher(_)
            | Event::MoveIn(_)
    )
}

impl Worker {
    /// Whether what the person did is still taken: a window that closes for Relaunch keeps a last
    /// setting, and begins nothing more.
    pub(super) fn takes(&self, event: &Event) -> bool {
        self.own.leaving.is_none() || !begins_work(event)
    }

    fn config_folder(&self) -> Option<PathBuf> {
        let folders = self.parts.folders.as_ref().ok()?;
        Some(folders.config.clone())
    }

    /// Asks the system for the running file's window start and which installation it is, beside
    /// the window: a slow disk holds no frame, and nothing of the launcher is offered until the
    /// answer is in.
    pub(super) fn start_self_update(&mut self) {
        let Some(mut running) = self.own.starting.take() else {
            return;
        };
        let config = self.config_folder();
        let log = Arc::clone(&self.parts.log);
        let sender = self.sender.clone();
        self.spawn("self-update start", move || {
            match &config {
                Some(config) => match update::window_started(config, &running) {
                    Ok(at_path) => running = at_path,
                    Err(error) => log(&format!("the self-update start: {error}")),
                },
                None => log("the self-update start: there is no settings folder"),
            }
            let installation = running.installation();
            deliver(
                &sender,
                Message::SelfUpdate(Box::new(Started {
                    running,
                    installation,
                })),
            );
        });
    }

    /// The start's answer.
    pub(super) fn self_update_started(&mut self, started: Started) {
        self.own.own = Own::Ready {
            running: Arc::new(started.running),
            installation: started.installation,
        };
    }

    /// The window painted its page after the opening and the system check's answer.
    pub(super) fn page_shown(&mut self) {
        self.own.page_shown = true;
    }

    /// Whether the system check has answered in this window. macOS runs none.
    #[cfg(any(target_os = "linux", windows))]
    pub(super) fn check_answered(&self) -> bool {
        self.report.is_some()
    }

    /// Whether the system check has answered in this window. macOS runs none.
    #[cfg(not(any(target_os = "linux", windows)))]
    #[expect(clippy::unused_self, reason = "the other systems look at their report")]
    pub(super) fn check_answered(&self) -> bool {
        true
    }

    /// Calls `first_usable_state` once, from beside the window, when the page has been painted
    /// after the system check and the settings are open: a window beside another one, or one whose
    /// folders were refused, is not usable yet, and the old version may still be needed. What it
    /// cannot do goes into the log.
    pub(super) fn check_usable(&mut self) {
        if self.own.was_usable
            || !self.own.page_shown
            || !self.check_answered()
            || self.state.is_none()
            || self.settings_refusal().is_some()
        {
            return;
        }
        let (Own::Ready { running, .. }, Some(config)) = (&self.own.own, self.config_folder())
        else {
            return;
        };
        let running = Arc::clone(running);
        let log = Arc::clone(&self.parts.log);
        self.own.was_usable = true;
        self.spawn("first usable state", move || {
            if let Err(error) = update::first_usable_state(&config, &running) {
                log(&format!("the first usable state: {error}"));
            }
        });
    }

    /// Why the window may not offer a newer launcher now, in the sentence Play says beside its
    /// button: the settings are not open, as while another launcher holds them or the data folder
    /// is held, or the data folder was refused. Every other control that needs the settings asks
    /// this through `folder_refusal`, and `show` reads the notice anew each time a screen is put
    /// together, so the notice, its button and the sentence Play says change together once the
    /// settings open.
    pub(super) fn settings_refusal(&self) -> Option<String> {
        #[cfg(any(target_os = "linux", windows))]
        {
            self.folder_refusal()
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            match &self.state_problem {
                Some(super::Unopened::DataFolder(sentence) | super::Unopened::Other(sentence)) => {
                    Some(sentence.clone())
                }
                None => None,
            }
        }
    }

    /// The newer launcher's notice, as the running file has it.
    pub(super) fn launcher_notice(&mut self) -> Option<NewLauncher> {
        if let Some(version) = &self.own.replaced {
            return Some(self.replaced_notice(version));
        }
        match &self.own.own {
            Own::Starting => None,
            Own::Untold => self.copy_notice(),
            Own::Ready { installation, .. } => match installation {
                Installation::Replaceable { .. } => self.replaceable_notice(),
                Installation::Package { manager, .. } => self.package_notice(*manager),
                Installation::Development { .. } => None,
                Installation::Unclear { .. } => self.copy_notice(),
            },
        }
    }

    /// The offer of a newer launcher that the list in use names, as a click on it names it.
    pub(super) fn launcher_offer(&mut self, updates: &Updates) -> Option<LauncherOffer> {
        let (version, size) = updates.offers().into_iter().find_map(|offer| match offer {
            Offer::Launcher { to, size, .. } => Some((to, size)),
            Offer::Larp { .. } | Offer::Proton { .. } => None,
        })?;
        let kept = self.own.offer.take();
        self.own.offer = kept
            .filter(|kept| kept.version == version && kept.size == size)
            .or_else(|| updates.launcher_offer());
        self.own.offer.clone()
    }

    /// Another list may count: its offer is read anew. A failure stays through that, whichever
    /// version is offered now, unless there was nothing to try again or there is nothing now.
    pub(super) fn launcher_offer_changed(&mut self) {
        let was_offered = self.own.offer.take().is_some();
        if !was_offered || !self.names_launcher() {
            self.own.failure = None;
        }
    }

    /// Whether the list in use names a newer launcher with a file for this system.
    fn names_launcher(&self) -> bool {
        self.updates.as_ref().is_some_and(|updates| {
            let offers = updates.offers();
            offers
                .iter()
                .any(|offer| matches!(offer, Offer::Launcher { .. }))
        })
    }

    /// A package install's notice: the version and its news, no button, and a line naming the
    /// package manager where one is known.
    fn package_notice(&self, manager: Option<PackageManager>) -> Option<NewLauncher> {
        let updates = self.updates.as_ref()?;
        let named = updates.offers().into_iter().find_map(|offer| match offer {
            Offer::Launcher { to, .. } => Some(to),
            Offer::Larp { .. } | Offer::Proton { .. } => None,
        });
        let version = named.or_else(|| updates.launcher_without_file())?;
        Some(NewLauncher {
            news: news_of(updates, &version),
            version: Some(version),
            line: Some(words::package_update(manager)),
            failed: false,
            action: LauncherAction::None,
            enabled: true,
        })
    }

    /// The notice once the new file lies in the running one's place.
    fn replaced_notice(&self, version: &str) -> NewLauncher {
        let waits = self.relaunch_waits();
        let failure = self
            .own
            .relaunch_failure
            .as_ref()
            .filter(|_| waits.is_none());
        NewLauncher {
            version: Some(version.to_owned()),
            news: words::REPLACED.to_owned(),
            line: waits
                .map(words::relaunch_waits)
                .or_else(|| failure.map(|failure| failure.sentence.clone())),
            failed: failure.is_some(),
            action: if failure.is_none_or(|failure| failure.retry) {
                LauncherAction::Relaunch
            } else {
                LauncherAction::None
            },
            enabled: waits.is_none(),
        }
    }

    /// A replaceable running file's notice: the offer and its button, or the download's percent and
    /// CANCEL. While the settings are not open, the offer stands without its button and says what
    /// Play says. Once the swap begins, the button is gone: a cancel does nothing any more.
    pub(super) fn replaceable_notice(&mut self) -> Option<NewLauncher> {
        let updates = self.updates.clone()?;
        if let Some(download) = &self.news.launcher {
            return Some(NewLauncher {
                version: Some(download.version.clone()),
                news: news_of(&updates, &download.version),
                line: Some(words::getting_launcher(download.percent)),
                failed: false,
                action: if download.swapping {
                    LauncherAction::None
                } else {
                    LauncherAction::Cancel
                },
                enabled: true,
            });
        }
        let offer = self.launcher_offer(&updates);
        let failure = self.own.failure.as_ref();
        let line = failure.map(|failure| failure.sentence.clone());
        let failed = failure.is_some();
        let Some(offer) = offer else {
            return match updates.launcher_without_file() {
                Some(version) => Some(NewLauncher {
                    version: Some(version),
                    news: words::NO_LAUNCHER_FILE.to_owned(),
                    line,
                    failed,
                    action: LauncherAction::None,
                    enabled: true,
                }),
                None => line.map(|line| NewLauncher {
                    version: None,
                    news: words::NOT_REPLACED.to_owned(),
                    line: Some(line),
                    failed,
                    action: LauncherAction::None,
                    enabled: true,
                }),
            };
        };
        let can_try = failure.is_none_or(|failure| failure.retry) && !self.game_underway();
        let waits = self.settings_refusal().or_else(|| {
            (can_try && self.clear_underway()).then(|| words::LAUNCHER_WAITS.to_owned())
        });
        if waits.is_some() {
            return Some(NewLauncher {
                news: news_of(&updates, &offer.version),
                version: Some(offer.version),
                line: waits,
                failed: false,
                action: LauncherAction::None,
                enabled: true,
            });
        }
        Some(NewLauncher {
            version: Some(offer.version.clone()),
            news: if failed {
                words::NOT_REPLACED.to_owned()
            } else {
                news_of(&updates, &offer.version)
            },
            line,
            failed,
            action: if can_try {
                LauncherAction::Get(offer)
            } else {
                LauncherAction::None
            },
            enabled: true,
        })
    }

    /// The person clicked the offer `clicked`: a replaceable running file is replaced by it, and an
    /// unclear one keeps today's download into the download folder.
    pub(super) fn get_launcher(&mut self, clicked: LauncherOffer) {
        // A clear deletes what a cut-off download left, so the two never run beside each other.
        if self.game_underway()
            || self.clear_underway()
            || self.news.launcher.is_some()
            || self.own.is_replaced()
            || self.settings_refusal().is_some()
        {
            return;
        }
        let Some(updates) = self.updates.clone() else {
            return;
        };
        match &self.own.own {
            Own::Starting
            | Own::Ready {
                installation: Installation::Package { .. } | Installation::Development { .. },
                ..
            } => {}
            Own::Ready {
                running,
                installation: Installation::Replaceable { .. },
            } => {
                let running = Arc::clone(running);
                self.replace_launcher(updates, running, clicked);
            }
            Own::Untold
            | Own::Ready {
                installation: Installation::Unclear { .. },
                ..
            } => self.copy_launcher(updates, &clicked),
        }
    }

    /// Replaces the running file with the clicked offer, beside the window. The engine refuses the
    /// click once the list in use names another file.
    fn replace_launcher(
        &mut self,
        updates: Arc<Updates>,
        running: Arc<Running>,
        clicked: LauncherOffer,
    ) {
        let sentence = match self.state.as_mut().map(State::judge) {
            Some(Ok(data)) => {
                self.own.failure = None;
                self.news.downloads = self.news.downloads.wrapping_add(1);
                let (number, cancel) = (self.news.downloads, Cancel::default());
                self.news.launcher = Some(Download {
                    number,
                    version: clicked.version.clone(),
                    cancel: cancel.clone(),
                    percent: 0,
                    swapping: false,
                });
                let sender = self.sender.clone();
                let swap = SwapGate::default();
                let swapping = swap.clone();
                let replacing =
                    thread::Builder::new()
                        .name("new launcher".into())
                        .spawn(move || {
                            let mut said = 0;
                            let got = updates.replace_self(
                                &running,
                                &data,
                                &clicked,
                                &cancel,
                                &swapping,
                                &mut |told| match told {
                                    ReplaceProgress::Download(progress) => {
                                        let percent = percent_of(&progress);
                                        if percent != said {
                                            said = percent;
                                            deliver(
                                                &sender,
                                                Message::NewLauncher(
                                                    number,
                                                    LauncherTold::Progress(percent),
                                                ),
                                            );
                                        }
                                    }
                                    ReplaceProgress::Swapping => deliver(
                                        &sender,
                                        Message::NewLauncher(number, LauncherTold::Swapping),
                                    ),
                                },
                            );
                            // The claim of the data folder goes before the launcher hears of the end.
                            drop(data);
                            deliver(
                                &sender,
                                Message::NewLauncher(
                                    number,
                                    LauncherTold::Ended(Box::new(LauncherEnd::Replaced(got))),
                                ),
                            );
                        });
                match replacing {
                    Ok(thread) => {
                        self.own.replacing = Some(Replacement { thread, swap });
                    }
                    Err(error) => {
                        self.log("the new launcher thread", &error);
                        self.news.launcher = None;
                        self.own.failure = Some(Failure {
                            sentence: words::FAULT.to_owned(),
                            retry: true,
                        });
                    }
                }
                return;
            }
            Some(Err(error)) => {
                self.log_data_folder(&error);
                words::start_error(&error, self.parts.home.as_deref())
            }
            None => words::FAULT.to_owned(),
        };
        self.own.failure = Some(Failure {
            sentence,
            retry: true,
        });
    }

    /// Waits for the swap of a replacement that began it before the window closes: on Windows
    /// nothing lies at the launcher's path between the swap's two renames, and the program's end
    /// there would leave it so. A replacement that had not begun its swap is only cancelled, and
    /// the window closes at once; only a disk call of the swap itself can hold the close.
    pub(super) fn finish_replacement(&mut self) {
        let Some(replacing) = self.own.replacing.take() else {
            return;
        };
        if replacing.swap.wait()
            && let Err(panic) = replacing.thread.join()
        {
            std::panic::resume_unwind(panic);
        }
    }

    /// How a replacement of the running file ended.
    pub(super) fn launcher_replaced(&mut self, result: Result<Replaced, ReplaceError>) {
        let error = match result {
            Ok(replaced) => {
                self.own.replaced = Some(replaced.version);
                return;
            }
            Err(error) => error,
        };
        if let ReplaceError::AlreadyReplaced { version, .. } = &error {
            // Another launcher put the listed update at the path and the engine wrote this
            // settings folder's record: the update is in place, and Relaunch starts it.
            self.own.replaced = Some(version.clone());
            self.own.failure = None;
            return;
        }
        self.log("the newer launcher", &error);
        let failure = words::replace_error(&error, self.parts.home.as_deref());
        // The engine read the list anew before it refused: what it offers now may be another file,
        // or none.
        self.own.offer = None;
        let gone = !self.names_launcher();
        // A cancelled download shows no error; the offer stands again.
        self.own.failure = failure.map(|failure| {
            if failure.retry && gone {
                Failure {
                    sentence: words::OFFER_GONE.to_owned(),
                    retry: false,
                }
            } else {
                failure
            }
        });
    }

    /// What Relaunch waits for before it can close the window, if anything: a game or a download,
    /// and whatever the person asked for whose outcome a closed window would lose.
    pub(super) fn relaunch_waits(&self) -> Option<RelaunchWait> {
        #[cfg(any(target_os = "linux", windows))]
        {
            if self.external_game.is_some() {
                return Some(RelaunchWait::GameRuns);
            }
            if let Some(job) = &self.job {
                if job.kind.is_game() {
                    return Some(if job.started.is_some() {
                        RelaunchWait::GameRuns
                    } else {
                        RelaunchWait::GameGettingReady
                    });
                }
                #[cfg(target_os = "linux")]
                if job.kind == super::play::Kind::Winecfg {
                    return Some(RelaunchWait::WinecfgOpen);
                }
                return Some(RelaunchWait::SixstarBusy);
            }
            if self.shelf.working() {
                return Some(RelaunchWait::BuildWork);
            }
            match self.own.held_outside {
                Some(Holder::Game) => return Some(RelaunchWait::GameRuns),
                Some(Holder::Setup) => return Some(RelaunchWait::SixstarBusy),
                None => {}
            }
            if self.storage_clearing() {
                return Some(RelaunchWait::Clearing);
            }
        }
        #[cfg(any(target_os = "linux", windows))]
        if self.mod_work().is_some() {
            return Some(RelaunchWait::ModWork);
        }
        #[cfg(any(target_os = "linux", windows))]
        if self.saves.writing
            || self.answering_changes()
            || self.exporting.is_some()
            || self.importing.is_some()
            || self.steam.working
        {
            return Some(RelaunchWait::Finishing);
        }
        // Until a search has answered, the settings file keeps the paths of before.
        self.cancel.is_some().then_some(RelaunchWait::Finishing)
    }

    /// Whether the worker looks at the data folder by the clock: a game started from outside dims
    /// Relaunch, and its end lights it up.
    #[cfg(any(target_os = "linux", windows))]
    pub(super) fn watching_relaunch(&self) -> bool {
        self.own.is_replaced() && self.own.leaving.is_none()
    }

    /// Looks who holds the data folder while Relaunch is on show. What this window does with the
    /// game's lock itself is no game from outside: [`Self::relaunch_waits`] names that work, and a
    /// look at the saves is over in a moment.
    #[cfg(any(target_os = "linux", windows))]
    pub(super) fn look_outside(&mut self) {
        if !self.watching_relaunch() || self.saves.reading {
            return;
        }
        let holds_it_here = self.job.is_some()
            || self.shelf.working()
            || self.saves.writing
            || self.answering_changes()
            || self.storage_clearing();
        #[cfg(any(target_os = "linux", windows))]
        let holds_it_here = holds_it_here || self.changing_mod();
        self.own.held_outside = if holds_it_here {
            None
        } else {
            self.data_folder()
                .and_then(|data| super::held_by(&data).ok().flatten())
        };
    }

    /// Whether Relaunch has to wait, asked anew.
    fn relaunch_held(&mut self) -> bool {
        #[cfg(any(target_os = "linux", windows))]
        self.look_outside();
        self.relaunch_waits().is_some()
    }

    #[cfg(any(target_os = "linux", windows))]
    fn reads_saves(&self) -> bool {
        self.saves.reading
    }

    /// macOS looks after no saves.
    #[cfg(not(any(target_os = "linux", windows)))]
    #[expect(clippy::unused_self, reason = "the other systems look at their saves")]
    fn reads_saves(&self) -> bool {
        false
    }

    /// The person pressed Relaunch: what can be told beforehand is asked while the window is still
    /// there, and then it closes as by hand.
    pub(super) fn try_relaunch(&mut self) {
        let Some(version) = self.own.replaced.clone() else {
            return;
        };
        if self.own.leaving.is_some() {
            return;
        }
        // The click that brings the window to the front makes it read the saves, and until they are
        // read nobody can tell whether it is a game that holds their lock.
        self.own.asked = self.reads_saves();
        if self.own.asked || self.relaunch_held() {
            return;
        }
        let (
            Own::Ready {
                running,
                installation,
            },
            Some(config),
        ) = (&self.own.own, self.config_folder())
        else {
            return;
        };
        let leaving = Relaunch {
            config,
            home: self.parts.home.clone(),
            log: Arc::clone(&self.parts.log),
            running: Arc::clone(running),
            installation: installation.clone(),
            version,
        };
        self.own.relaunch_failure = self.relaunch_refused(&leaving.config);
        // The whole new file was read: a game can have started since.
        if self.own.relaunch_failure.is_some() || self.relaunch_held() {
            return;
        }
        self.own.leaving = Some(leaving);
        // From here on nothing keeps the window open: a second start is told `no` at once.
        if let Some(answering) = &self.own.answering {
            answering.closing.store(true, Ordering::SeqCst);
        }
        self.screen.close = true;
    }

    /// Goes on with a Relaunch that waited for a look at the saves.
    pub(super) fn go_on_with_relaunch(&mut self) {
        if self.own.asked && !self.reads_saves() {
            self.try_relaunch();
        }
    }

    /// Why Relaunch would lose something or start nothing, which is said in the window instead.
    fn relaunch_refused(&mut self, config: &Path) -> Option<Failure> {
        if self.unsaved {
            self.save();
        }
        if self.holds_unsaved() {
            return Some(Failure {
                sentence: words::RELAUNCH_UNSAVED.to_owned(),
                retry: true,
            });
        }
        let error = update::can_relaunch(config).err()?;
        self.log("relaunching the new SixStar", &error);
        Some(words::relaunch_error(&error, self.parts.home.as_deref()))
    }

    /// Whether this window alone holds a change of the person's: its save failed, or the settings
    /// were not open for it.
    fn holds_unsaved(&self) -> bool {
        if self.state.is_some() {
            return self.unsaved;
        }
        let mut shown = self.on_file.clone();
        self.keep(&mut shown);
        shown != self.on_file
    }
}
