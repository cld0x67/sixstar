//! What the update check found, the versions the person can take, the newer launcher's download
//! and replacement of the running file. The hosts are asked on the update thread, and nothing here
//! waits for one; none of it uses the network while a game runs.

use std::path::PathBuf;
use std::sync::Arc;

use crate::engine::fetch::{self, Cancel};
use crate::engine::list::{Fault, Refused};
use crate::engine::update::{
    self, Checked, Event, Got, Installation, LauncherError, LauncherOffer, Offer, PackageManager,
    Part, ReplaceError, Replaced, Running, Updates,
};
use crate::ui::screen::{self, LauncherAction, NewLauncher, Offered};
use crate::ui::words;

use super::{Message, Worker, deliver};

/// What the window learned of its own file at the start, once `window_started` answered.
pub(super) struct Started {
    pub(super) running: Running,
    pub(super) installation: Installation,
}

/// What the window knows of its own launcher file.
#[derive(Default)]
enum Own {
    /// No running file was told, as a test that drives the worker without one: today's copy into
    /// the download folder stays.
    #[default]
    Legacy,
    /// The start is looked at beside the window: nothing of the launcher is offered yet.
    Starting,
    /// The running file, as `window_started` left it, and which installation it is: asked once at
    /// the start and handed on.
    Ready {
        running: Arc<Running>,
        installation: Installation,
    },
}

/// A failed step of the newer launcher's notice, under the offer it belongs to.
struct OfferFailure {
    version: String,
    failure: words::Failure,
}

/// What the launcher knows of its updates beside the list in use.
#[derive(Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "one flag per unrelated fact of the update check and the window's start"
)]
pub(super) struct News {
    checking: bool,
    /// How the last check ended.
    checked: Option<Checked>,
    /// A list was taken since the start: the kept one refused then counts no more.
    list_taken: bool,
    /// The offers the person took while a game ran, by version.
    waiting: Vec<(Offered, String)>,
    /// The offer whose yes could not be saved.
    unsaved: Option<Offered>,
    launcher: Option<Download>,
    /// How the last download of a newer launcher ended, by its version.
    launcher_ended: Option<(String, Ended)>,
    /// Counts those downloads; only the one under way is listened to.
    downloads: u64,
    /// What is known of the running file.
    own: Own,
    /// The running file the start asks `window_started` about, until its answer is in.
    starting: Option<Running>,
    /// The offer the screen names, which a click names.
    shown_offer: Option<LauncherOffer>,
    /// Why a click on the offer failed.
    offer_failure: Option<OfferFailure>,
    /// The version a replacement put at the running file's path.
    replaced: Option<String>,
    /// Whether Relaunch already started the new file.
    relaunching: bool,
    /// Why Relaunch did not start the new file.
    relaunch_failure: Option<words::Failure>,
    /// The newer launcher's notice, as the page shows it.
    notice: Option<NewLauncher>,
    /// Whether the page after the opening was painted.
    page_shown: bool,
    /// Whether `first_usable_state` was called.
    first_usable_called: bool,
    /// Who holds the data folder outside this window, looked at while Relaunch is on show.
    #[cfg(any(target_os = "linux", windows))]
    held_outside: Option<crate::engine::launch::Holder>,
}

impl News {
    /// Whether a newer launcher is being downloaded now.
    pub(super) fn downloading(&self) -> bool {
        self.launcher.is_some()
    }

    /// The running file the window starts as: `window_started` and which installation it is are
    /// asked beside the window, before anything of the launcher is offered.
    pub(super) fn start(&mut self, running: Option<Running>) {
        if let Some(running) = running {
            self.own = Own::Starting;
            self.starting = Some(running);
        }
    }

    /// The running file the window started as, once the start's answer is in.
    fn running(&self) -> Option<Arc<Running>> {
        match &self.own {
            Own::Ready { running, .. } => Some(Arc::clone(running)),
            Own::Legacy | Own::Starting => None,
        }
    }

    /// Which installation the running file is, once the start's answer is in.
    fn installation(&self) -> Option<Installation> {
        match &self.own {
            Own::Ready { installation, .. } => Some(installation.clone()),
            Own::Legacy | Own::Starting => None,
        }
    }
}

/// The newer launcher being downloaded.
struct Download {
    number: u64,
    version: String,
    cancel: Cancel,
    percent: u8,
}

enum Ended {
    Saved(PathBuf),
    /// Why it did not come.
    Failed(String),
}

/// What the download of a newer launcher tells the launcher's thread.
pub(super) enum LauncherTold {
    /// How far it is, in percent.
    Progress(u8),
    Ended(Box<LauncherEnd>),
}

/// How a click on the newer launcher ended.
pub(super) enum LauncherEnd {
    /// Today's copy into the download folder.
    Copied(Result<Got, LauncherError>),
    /// A replacement of the running file.
    Replaced(Result<Replaced, ReplaceError>),
}

fn part(what: Offered) -> Part {
    match what {
        Offered::Larp => Part::Larp,
        Offered::Proton => Part::Proton,
    }
}

impl Worker {
    /// What the update thread told.
    pub(super) fn update_told(&mut self, event: Event) {
        match event {
            Event::Checking => self.news.checking = true,
            Event::Checked(checked) => {
                self.news.checking = false;
                if matches!(checked, Checked::New(_)) {
                    self.news.list_taken = true;
                    if self.news.launcher.is_none() {
                        self.news.shown_offer = None;
                    }
                    self.versions_changed();
                }
                self.news.checked = Some(checked);
            }
        }
    }

    /// Another list or another version counts: what is downloaded, installed and offered is looked
    /// at again.
    fn versions_changed(&mut self) {
        #[cfg(any(target_os = "linux", windows))]
        {
            self.look_at_builds();
            self.files_looked_for();
            self.start_check();
        }
    }

    /// Reads the list and the versions again as another window left them.
    pub(super) fn catch_up(&mut self) {
        if let Some(updates) = &self.updates {
            updates.catch_up();
        }
        if let Some(lists) = &mut self.lists {
            lists.catch_up();
        }
        if self.news.launcher.is_none() {
            self.news.shown_offer = None;
        }
    }

    pub(super) fn check_updates(&mut self) {
        if self.news.checking {
            return;
        }
        match &self.updates {
            Some(updates) => updates.check_now(),
            None => (self.parts.log)("no update check: there is no settings folder"),
        }
    }

    /// Whether a game runs or gets ready, from this window or from outside it.
    #[cfg(any(target_os = "linux", windows))]
    fn game_underway(&self) -> bool {
        self.external_game.is_some() || self.job.as_ref().is_some_and(|job| job.kind.is_game())
    }

    /// macOS starts no game yet.
    #[cfg(not(any(target_os = "linux", windows)))]
    #[expect(clippy::unused_self, reason = "the other systems look at their game")]
    fn game_underway(&self) -> bool {
        false
    }

    /// The person takes the offer of `version`. A newer list may have offered another one since:
    /// then nothing is taken. While a game runs the answer waits, because what that game was
    /// started with is what its start keeps.
    pub(super) fn take_offer(&mut self, what: Offered, version: String) {
        if self.game_underway() {
            if !self.news.waiting.contains(&(what, version.clone())) {
                self.news.waiting.push((what, version));
            }
            return;
        }
        let Some(updates) = self.updates.clone() else {
            return;
        };
        // Another window may have taken a newer one: the answer to this offer no longer counts.
        updates.catch_up();
        if offered(&updates, what).as_ref() != Some(&version) {
            return;
        }
        match updates.say_yes(part(what)) {
            Ok(()) => {
                self.news.unsaved = None;
                self.versions_changed();
            }
            Err(error) => {
                self.log("the answer to an update", &error);
                self.news.unsaved = Some(what);
            }
        }
    }

    /// The game has ended: the offers taken while it ran are taken now.
    #[cfg(any(target_os = "linux", windows))]
    pub(super) fn take_waiting_offers(&mut self) {
        for (what, version) in std::mem::take(&mut self.news.waiting) {
            self.take_offer(what, version);
        }
    }

    /// The larp and Proton the person can take now.
    pub(super) fn offers_shown(&self) -> Vec<screen::Offer> {
        let Some(updates) = &self.updates else {
            return Vec::new();
        };
        updates
            .offers()
            .into_iter()
            .filter_map(|offer| {
                let (what, version, notes, size) = match offer {
                    Offer::Larp {
                        to,
                        shaders_compile_again,
                        test_build,
                        size,
                        ..
                    } => (
                        Offered::Larp,
                        to,
                        words::offer_notes(shaders_compile_again, test_build),
                        size,
                    ),
                    Offer::Proton { to, size, .. } => (Offered::Proton, to, String::new(), size),
                    Offer::Launcher { .. } => return None,
                };
                Some(screen::Offer {
                    what,
                    sentence: words::offer(what, &version),
                    notes,
                    size,
                    waits: self
                        .news
                        .waiting
                        .iter()
                        .any(|(waits, taken)| *waits == what && *taken == version),
                    problem: (self.news.unsaved == Some(what))
                        .then(|| words::ANSWER_NOT_SAVED.to_owned()),
                    version,
                })
            })
            .collect()
    }

    /// Asks the system for the running file's window start and which installation it is, beside
    /// the window: a slow disk holds no frame, and nothing of the launcher is offered until the
    /// answer is in.
    pub(super) fn start_self_update(&mut self) {
        let Some(running) = self.news.starting.take() else {
            return;
        };
        let config = self
            .parts
            .folders
            .as_ref()
            .ok()
            .map(|folders| folders.config.clone());
        let log = Arc::clone(&self.parts.log);
        let sender = self.sender.clone();
        self.spawn("self-update start", move || {
            let mut running = running;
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

    /// The start's answer: the running file, as `window_started` left it, and which installation
    /// it is.
    pub(super) fn self_update_started(&mut self, started: Started) {
        self.news.own = Own::Ready {
            running: Arc::new(started.running),
            installation: started.installation,
        };
        // A page shown and a check answered before the start's answer came still wait for it.
        self.check_usable();
    }

    /// The window painted its page after the opening: with the system check answered, that is the
    /// new program's first usable state.
    pub(super) fn page_shown(&mut self) {
        self.news.page_shown = true;
        self.check_usable();
    }

    /// Whether the system check has answered in this window. macOS runs none.
    pub(super) fn check_answered(&self) -> bool {
        #[cfg(any(target_os = "linux", windows))]
        {
            self.report.is_some()
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            true
        }
    }

    /// Calls `first_usable_state` once, from beside the window, when the first screen after the
    /// system check has been painted. What it cannot do goes into the log.
    pub(super) fn check_usable(&mut self) {
        if self.news.first_usable_called || !self.news.page_shown || !self.check_answered() {
            return;
        }
        let Some(running) = self.news.running() else {
            return;
        };
        let Some(config) = self
            .parts
            .folders
            .as_ref()
            .ok()
            .map(|folders| folders.config.clone())
        else {
            return;
        };
        self.news.first_usable_called = true;
        let log = Arc::clone(&self.parts.log);
        self.spawn("first usable state", move || {
            if let Err(error) = update::first_usable_state(&config, &running) {
                log(&format!("the first usable state: {error}"));
            }
        });
    }

    /// Builds the newer launcher's notice from what the window knows now.
    pub(super) fn compute_launcher_notice(&mut self) {
        self.news.notice = self.launcher_notice_now();
    }

    /// The newer launcher's notice, as the page shows it now.
    pub(super) fn launcher_notice(&self) -> Option<NewLauncher> {
        self.news.notice.clone()
    }

    fn launcher_notice_now(&mut self) -> Option<NewLauncher> {
        if matches!(&self.news.own, Own::Starting) {
            return None;
        }
        match self.news.installation() {
            Some(Installation::Replaceable { .. }) => self.replaceable_notice(),
            Some(Installation::Package { manager, .. }) => self.package_notice(manager),
            Some(Installation::Development { .. }) => None,
            Some(Installation::Unclear { .. }) | None => self.copy_notice(),
        }
    }

    /// Today's notice: the download into the download folder.
    fn copy_notice(&self) -> Option<NewLauncher> {
        let updates = self.updates.as_ref()?;
        let offer = updates.offers().into_iter().find_map(|offer| match offer {
            Offer::Launcher { to, news, size, .. } => Some((to, news, size)),
            Offer::Larp { .. } | Offer::Proton { .. } => None,
        });
        let Some((version, news, size)) = offer else {
            return updates.launcher_without_file().map(|version| NewLauncher {
                sentence: words::no_launcher_file(&version),
                line: None,
                failed: false,
                action: LauncherAction::None,
                enabled: true,
            });
        };
        let get = if self.game_underway() {
            LauncherAction::None
        } else {
            LauncherAction::Get(size)
        };
        let ended = self.news.launcher_ended.as_ref();
        let (line, failed, action) = match (
            &self.news.launcher,
            ended
                .filter(|(of, _)| *of == version)
                .map(|(_, ended)| ended),
        ) {
            (Some(download), _) => (
                Some(words::getting_launcher(&download.version, download.percent)),
                false,
                LauncherAction::Cancel,
            ),
            (None, Some(Ended::Saved(folder))) => (
                Some(words::launcher_saved(
                    &version,
                    folder,
                    self.parts.home.as_deref(),
                )),
                false,
                LauncherAction::None,
            ),
            (None, Some(Ended::Failed(sentence))) => (Some(sentence.clone()), true, get),
            (None, None) => (None, false, get),
        };
        Some(NewLauncher {
            sentence: words::new_launcher(&version, &news),
            line,
            failed,
            action,
            enabled: true,
        })
    }

    /// A package install's notice: the version and its news, no button, and a line naming the
    /// package manager where one is known.
    fn package_notice(&self, manager: Option<PackageManager>) -> Option<NewLauncher> {
        let updates = self.updates.as_ref()?;
        let announcement = updates
            .offers()
            .into_iter()
            .find_map(|offer| match offer {
                Offer::Launcher { to, news, .. } => Some((to, news)),
                Offer::Larp { .. } | Offer::Proton { .. } => None,
            })
            .or_else(|| {
                updates.launcher_without_file().map(|version| {
                    let news = updates
                        .with_lists(|lists| {
                            lists
                                .current()
                                .launcher
                                .as_ref()
                                .filter(|launcher| launcher.version == version)
                                .map(|launcher| launcher.news.clone())
                        })
                        .unwrap_or_default();
                    (version, news)
                })
            });
        let (version, news) = announcement?;
        Some(NewLauncher {
            sentence: words::new_launcher(&version, &news),
            line: Some(words::package_update(manager)),
            failed: false,
            action: LauncherAction::None,
            enabled: true,
        })
    }

    /// A replaceable running file's notice: the offer and its button, the download's percent and
    /// CANCEL, or, once replaced, cloudy's sentence with Relaunch.
    fn replaceable_notice(&mut self) -> Option<NewLauncher> {
        if let Some(version) = self.news.replaced.clone() {
            let waits = self.relaunch_waits();
            let failure = self.news.relaunch_failure.clone();
            let (line, failed, action, enabled) = match (&waits, &failure) {
                (Some(what), _) => (
                    Some(words::relaunch_waits(*what)),
                    false,
                    LauncherAction::Relaunch,
                    false,
                ),
                (None, Some(failure)) => (
                    Some(failure.sentence.clone()),
                    true,
                    if failure.retry {
                        LauncherAction::Relaunch
                    } else {
                        LauncherAction::None
                    },
                    true,
                ),
                (None, None) => (None, false, LauncherAction::Relaunch, true),
            };
            return Some(NewLauncher {
                sentence: words::updated(&version),
                line,
                failed,
                action,
                enabled,
            });
        }
        let updates = self.updates.clone()?;
        let current = updates.offers().into_iter().find_map(|offer| match offer {
            Offer::Launcher { to, news, size, .. } => Some((to, news, size)),
            Offer::Larp { .. } | Offer::Proton { .. } => None,
        });
        let stale = !matches!(
            (&self.news.shown_offer, &current),
            (Some(shown), Some((version, _, size)))
                if shown.version == *version && shown.size == *size
        );
        if stale && self.news.launcher.is_none() {
            self.news.shown_offer = updates.launcher_offer();
        }
        let Some(clicked) = self.news.shown_offer.clone() else {
            let failure = self.news.offer_failure.as_ref();
            return match updates.launcher_without_file() {
                Some(version) => Some(NewLauncher {
                    sentence: words::no_launcher_file(&version),
                    line: failure.map(|failure| failure.failure.sentence.clone()),
                    failed: failure.is_some(),
                    action: LauncherAction::None,
                    enabled: true,
                }),
                None => failure.map(|failure| NewLauncher {
                    sentence: failure.failure.sentence.clone(),
                    line: None,
                    failed: true,
                    action: LauncherAction::None,
                    enabled: true,
                }),
            };
        };
        let news = current
            .as_ref()
            .filter(|(version, _, _)| *version == clicked.version)
            .map(|(_, news, _)| news.clone())
            .or_else(|| {
                updates.with_lists(|lists| {
                    lists
                        .current()
                        .launcher
                        .as_ref()
                        .filter(|launcher| launcher.version == clicked.version)
                        .map(|launcher| launcher.news.clone())
                })
            })
            .unwrap_or_default();
        if let Some(download) = &self.news.launcher {
            return Some(NewLauncher {
                sentence: words::new_launcher(&clicked.version, &news),
                line: Some(words::getting_launcher(&download.version, download.percent)),
                failed: false,
                action: LauncherAction::Cancel,
                enabled: true,
            });
        }
        let get = if self.game_underway() {
            LauncherAction::None
        } else {
            LauncherAction::Get(clicked.size)
        };
        let failure = self
            .news
            .offer_failure
            .as_ref()
            .filter(|failure| failure.version == clicked.version);
        let (line, failed, action) = match failure {
            Some(failure) if failure.failure.retry => {
                (Some(failure.failure.sentence.clone()), true, get)
            }
            Some(failure) => (
                Some(failure.failure.sentence.clone()),
                true,
                LauncherAction::None,
            ),
            None => (None, false, get),
        };
        Some(NewLauncher {
            sentence: words::new_launcher(&clicked.version, &news),
            line,
            failed,
            action,
            enabled: true,
        })
    }

    /// What Relaunch waits for before it can start the new file, if anything.
    pub(super) fn relaunch_waits(&self) -> Option<words::RelaunchWait> {
        #[cfg(any(target_os = "linux", windows))]
        {
            if self.external_game.is_some() {
                return Some(words::RelaunchWait::GameRuns);
            }
            if let Some(job) = &self.job {
                if job.kind.is_game() {
                    return Some(if job.started.is_some() {
                        words::RelaunchWait::GameRuns
                    } else {
                        words::RelaunchWait::GameGettingReady
                    });
                }
                #[cfg(target_os = "linux")]
                if job.kind == super::play::Kind::Winecfg {
                    return Some(words::RelaunchWait::WinecfgOpen);
                }
                return Some(words::RelaunchWait::SixstarBusy);
            }
            if self.shelf.working() {
                return Some(words::RelaunchWait::BuildWork);
            }
            if self.news.held_outside == Some(crate::engine::launch::Holder::Game) {
                return Some(words::RelaunchWait::GameRuns);
            }
            if self.news.held_outside.is_some() {
                return Some(words::RelaunchWait::SixstarBusy);
            }
            if self.storage_clearing() {
                return Some(words::RelaunchWait::Clearing);
            }
        }
        #[cfg(target_os = "linux")]
        if self.mod_work().is_some() {
            return Some(words::RelaunchWait::ModWork);
        }
        None
    }

    /// Whether the worker looks at the data folder between messages: while Relaunch is on show, a
    /// game started from outside dims it and lets it go by itself.
    pub(super) fn watching_relaunch(&self) -> bool {
        self.news.replaced.is_some() && !self.news.relaunching
    }

    /// Looks who holds the data folder while Relaunch is on show, outside this window's own work.
    pub(super) fn watch_relaunch(&mut self) {
        #[cfg(any(target_os = "linux", windows))]
        {
            if !self.watching_relaunch() {
                return;
            }
            if self.job.is_some()
                || self.saves.reading
                || self.saves.writing
                || self.news.launcher.is_some()
                || self.changes_busy()
                || self.storage_clearing()
            {
                return;
            }
            #[cfg(target_os = "linux")]
            if self.changing_mod() {
                return;
            }
            let held = self
                .data_folder()
                .map(|data| crate::engine::launch::holder(&data))
                .and_then(Result::ok)
                .flatten();
            self.news.held_outside = held;
        }
    }

    /// Starts the new file at the recorded path and closes the window. The claim on the data
    /// folder is given back before the new program asks for it, and taken again when the start
    /// failed.
    pub(super) fn try_relaunch(&mut self) {
        if self.news.replaced.is_none() || self.news.relaunching {
            return;
        }
        // A game started outside since the last look holds the folder now.
        self.watch_relaunch();
        if self.relaunch_waits().is_some() {
            return;
        }
        let Some(config) = self
            .parts
            .folders
            .as_ref()
            .ok()
            .map(|folders| folders.config.clone())
        else {
            return;
        };
        // What is left of the window's hold on the folders ends before the new program opens
        // them: pending save jobs finish, the settings-check threads end, and the claims go.
        #[cfg(any(target_os = "linux", windows))]
        {
            self.finish_saves();
            self.finish_changes();
        }
        self.state.take();
        match update::relaunch(&config) {
            Ok(()) => {
                self.news.relaunching = true;
                self.news.relaunch_failure = None;
                self.screen.close = true;
            }
            Err(error) => {
                self.log("relaunching the new SixStar", &error);
                // The window stays and works: its claims are taken again.
                self.open_state();
                self.judged = None;
                self.news.relaunch_failure =
                    Some(words::relaunch_error(&error, self.parts.home.as_deref()));
            }
        }
    }

    /// Why the updates kept on the disk do not count, where a list taken since does not.
    fn kept_refused(&self) -> Option<&'static str> {
        if self.news.list_taken {
            return None;
        }
        self.updates.as_ref()?.with_lists(|lists| {
            lists.refused_at_start().map(|refused| match refused {
                Refused::NewerFormat { .. } => words::NEWER_SIXSTAR_NEEDED,
                _ => words::UPDATES_DAMAGED,
            })
        })
    }

    /// The day of the list in use, once updates may be missing.
    fn stale(&self) -> Option<String> {
        let now = (self.parts.clock)();
        self.updates.as_ref()?.with_lists(|lists| {
            let list = lists.current();
            list.is_stale(now)
                .then(|| words::no_updates_since(list.date))
        })
    }

    /// The Updates page's sentences: what stands about the list in use, then how the last or the
    /// running check went.
    pub(super) fn update_news(&self) -> Option<String> {
        let unknown = self.updates.as_ref().is_some_and(|updates| {
            updates.with_lists(|lists| {
                lists.current().left_out.iter().any(|entry| {
                    matches!(entry.part, "preset" | "fix")
                        && matches!(entry.why, Fault::UnknownSetting(_))
                })
            })
        });
        let outcome = if self.news.checking {
            Some(words::CHECKING_UPDATES.to_owned())
        } else {
            let waiting = self
                .updates
                .as_ref()
                .is_some_and(|updates| !updates.offers().is_empty());
            self.news.checked.as_ref().and_then(|checked| {
                words::checked(
                    checked,
                    waiting,
                    self.more.daily_update_check,
                    (self.parts.clock)(),
                )
            })
        };
        let mut lines: Vec<String> = [
            self.kept_refused().map(str::to_owned),
            self.stale(),
            unknown.then(|| words::UNKNOWN_SETTINGS.to_owned()),
            outcome,
        ]
        .into_iter()
        .flatten()
        .collect();
        lines.dedup();
        (!lines.is_empty()).then(|| lines.join("\n"))
    }

    /// The sentence beside Play about updates, once nothing else has one there. The launcher's
    /// notice says the same as the page.
    #[cfg(any(target_os = "linux", windows))]
    pub(super) fn update_advice(&self) -> Option<String> {
        let needs_newer = matches!(
            &self.news.checked,
            Some(Checked::Refused(refusals))
                if refusals.iter().any(|refusal| matches!(refusal.why, Refused::NewerFormat { .. }))
        );
        if needs_newer {
            return Some(words::NEWER_SIXSTAR_NEEDED.to_owned());
        }
        self.kept_refused()
            .map(str::to_owned)
            .or_else(|| self.stale())
            .or_else(|| self.taken())
            .or_else(|| {
                self.news
                    .notice
                    .as_ref()
                    .map(|notice| notice.sentence.clone())
            })
    }

    /// What the next Play brings because the person took its offer. larp's official release comes
    /// only while it is the chosen build.
    #[cfg(any(target_os = "linux", windows))]
    fn taken(&self) -> Option<String> {
        let maker = self
            .known_card
            .as_ref()
            .and_then(crate::engine::list::CardMaker::of);
        let next = self.updates.as_ref()?.with_start(maker, |_, next| next);
        let larp = next
            .before
            .larp
            .and(next.larp)
            .filter(|_| self.more.build.is_none())
            .map(|larp| words::offer_taken(Offered::Larp, &larp.version));
        larp.or_else(|| {
            next.before
                .proton
                .map(|_| words::offer_taken(Offered::Proton, &next.proton.version))
        })
    }

    /// Downloads the newer launcher beside the window once the data folder it goes through is
    /// judged; a replaceable running file replaces this program's own file instead.
    pub(super) fn get_launcher(&mut self) {
        if self.game_underway() || self.news.launcher.is_some() || self.news.replaced.is_some() {
            return;
        }
        let Some(updates) = self.updates.clone() else {
            return;
        };
        let replace = match &self.news.own {
            Own::Starting => return,
            Own::Legacy => false,
            Own::Ready { installation, .. } => match installation {
                Installation::Replaceable { .. } => true,
                Installation::Unclear { .. } => false,
                Installation::Package { .. } | Installation::Development { .. } => return,
            },
        };
        if replace {
            self.replace_launcher(&updates);
        } else {
            self.copy_launcher(&updates);
        }
    }

    /// Today's download: the new launcher into the download folder.
    fn copy_launcher(&mut self, updates: &Arc<Updates>) {
        let offered = updates.offers().into_iter().find_map(|offer| match offer {
            Offer::Launcher { to, .. } => Some(to),
            Offer::Larp { .. } | Offer::Proton { .. } => None,
        });
        let Some(version) = offered else {
            return;
        };
        let judged = self.state.as_mut().map(crate::engine::state::State::judge);
        let data = match judged {
            Some(Ok(data)) => data,
            Some(Err(error)) => {
                self.log("the data folder", &error);
                let sentence = words::start_error(&error, self.parts.home.as_deref());
                self.news.launcher_ended = Some((version, Ended::Failed(sentence)));
                return;
            }
            None => {
                self.news.launcher_ended = Some((version, Ended::Failed(words::FAULT.to_owned())));
                return;
            }
        };
        let Some(folder) = self.parts.download_folder.clone() else {
            self.news.launcher_ended = Some((version, Ended::Failed(words::FAULT.to_owned())));
            return;
        };
        self.news.downloads = self.news.downloads.wrapping_add(1);
        let (number, cancel) = (self.news.downloads, Cancel::default());
        self.news.launcher_ended = None;
        self.news.launcher = Some(Download {
            number,
            version,
            cancel: cancel.clone(),
            percent: 0,
        });
        let sender = self.sender.clone();
        let updates = Arc::clone(updates);
        self.spawn("new launcher", move || {
            let mut said = 0;
            let got = updates.get_launcher(&data, &folder, &cancel, &mut |progress| {
                let percent = percent_of(&progress);
                if percent != said {
                    said = percent;
                    deliver(
                        &sender,
                        Message::NewLauncher(number, LauncherTold::Progress(percent)),
                    );
                }
            });
            // The claim of the data folder goes before the launcher hears of the end.
            drop(data);
            deliver(
                &sender,
                Message::NewLauncher(
                    number,
                    LauncherTold::Ended(Box::new(LauncherEnd::Copied(got))),
                ),
            );
        });
    }

    /// Replaces the running file with the offer the screen named, beside the window.
    fn replace_launcher(&mut self, updates: &Arc<Updates>) {
        let (Some(clicked), Some(running)) = (self.news.shown_offer.clone(), self.news.running())
        else {
            return;
        };
        let judged = self.state.as_mut().map(crate::engine::state::State::judge);
        let data = match judged {
            Some(Ok(data)) => data,
            Some(Err(error)) => {
                self.log("the data folder", &error);
                let sentence = words::start_error(&error, self.parts.home.as_deref());
                self.news.offer_failure = Some(OfferFailure {
                    version: clicked.version,
                    failure: words::Failure {
                        sentence,
                        retry: true,
                    },
                });
                return;
            }
            None => {
                self.news.offer_failure = Some(OfferFailure {
                    version: clicked.version,
                    failure: words::Failure {
                        sentence: words::FAULT.to_owned(),
                        retry: true,
                    },
                });
                return;
            }
        };
        self.news.downloads = self.news.downloads.wrapping_add(1);
        let (number, cancel) = (self.news.downloads, Cancel::default());
        self.news.offer_failure = None;
        self.news.launcher = Some(Download {
            number,
            version: clicked.version.clone(),
            cancel: cancel.clone(),
            percent: 0,
        });
        let sender = self.sender.clone();
        let updates = Arc::clone(updates);
        self.spawn("new launcher", move || {
            let mut said = 0;
            let got = updates.replace_self(&running, &data, &clicked, &cancel, &mut |progress| {
                let percent = percent_of(&progress);
                if percent != said {
                    said = percent;
                    deliver(
                        &sender,
                        Message::NewLauncher(number, LauncherTold::Progress(percent)),
                    );
                }
            });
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
    }

    /// What the download of this number told, when it is the one under way.
    pub(super) fn launcher_told(&mut self, number: u64, told: LauncherTold) {
        let Some(download) = self
            .news
            .launcher
            .as_mut()
            .filter(|download| download.number == number)
        else {
            return;
        };
        let ended = match told {
            LauncherTold::Progress(percent) => {
                download.percent = percent;
                return;
            }
            LauncherTold::Ended(ended) => *ended,
        };
        let version = download.version.clone();
        self.news.launcher = None;
        match ended {
            LauncherEnd::Copied(got) => {
                let ended = match got {
                    Ok(got) => Some(Ended::Saved(
                        got.path.parent().map_or_else(PathBuf::new, Into::into),
                    )),
                    Err(error) => {
                        self.log("the newer launcher", &error);
                        words::launcher_error(&error, self.parts.home.as_deref()).map(Ended::Failed)
                    }
                };
                self.news.launcher_ended = ended.map(|ended| (version, ended));
            }
            LauncherEnd::Replaced(result) => self.launcher_replaced(&version, result),
        }
    }

    /// How a replacement of the running file ended.
    fn launcher_replaced(&mut self, version: &str, result: Result<Replaced, ReplaceError>) {
        match result {
            Ok(replaced) => {
                self.news.replaced = Some(replaced.version);
                self.news.offer_failure = None;
                self.news.launcher_ended = None;
                self.news.relaunch_failure = None;
                self.news.shown_offer = None;
                #[cfg(any(target_os = "linux", windows))]
                {
                    self.news.held_outside = None;
                }
            }
            Err(error) => {
                self.log("the newer launcher", &error);
                let changed = matches!(error, ReplaceError::OfferChanged);
                if changed && let Some(updates) = &self.updates {
                    updates.catch_up();
                    self.news.shown_offer = None;
                }
                let Some(failure) = words::replace_error(&error, self.parts.home.as_deref()) else {
                    // A cancelled download shows no error; the offer stands again.
                    self.news.offer_failure = None;
                    return;
                };
                let version = if changed {
                    self.launcher_offer_version()
                        .unwrap_or_else(|| version.to_owned())
                } else {
                    version.to_owned()
                };
                self.news.offer_failure = Some(OfferFailure { version, failure });
            }
        }
    }

    /// The version of the newer launcher the list names now, if it names a file for this system.
    fn launcher_offer_version(&self) -> Option<String> {
        let updates = self.updates.as_ref()?;
        updates.offers().into_iter().find_map(|offer| match offer {
            Offer::Launcher { to, .. } => Some(to),
            Offer::Larp { .. } | Offer::Proton { .. } => None,
        })
    }

    /// Stops the download of the newer launcher: the person asked, a game starts, or its data
    /// folder is left.
    pub(super) fn cancel_launcher(&self) {
        if let Some(download) = &self.news.launcher {
            download.cancel.cancel();
        }
    }
}

/// The percent of a download's progress, as the percent line shows it.
fn percent_of(progress: &fetch::Progress) -> u8 {
    match progress.step {
        fetch::Step::Downloading | fetch::Step::Waiting => {
            words::share_percent(progress.done, progress.total)
        }
        fetch::Step::Checking | fetch::Step::Unpacking => 100,
    }
}

/// The version of `what` the person can take now.
fn offered(updates: &Updates, what: Offered) -> Option<String> {
    updates
        .offers()
        .into_iter()
        .find_map(|offer| match (offer, what) {
            (Offer::Larp { to, .. }, Offered::Larp)
            | (Offer::Proton { to, .. }, Offered::Proton) => Some(to),
            (Offer::Larp { .. } | Offer::Proton { .. } | Offer::Launcher { .. }, _) => None,
        })
}
