//! What the update check found, the versions the person can take, and the newer launcher's
//! download. The hosts are asked on the update thread, and nothing here waits for one; none of it
//! uses the network while a game runs.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

use crate::engine::fetch::{self, Cancel};
use crate::engine::list::{Fault, Refused};
use crate::engine::update::{
    Checked, Event, Got, LauncherError, LauncherOffer, Offer, Part, ReplaceError, Replaced, Updates,
};
use crate::ui::screen::{self, LauncherAction, NewLauncher, Offered};
use crate::ui::words;

use super::{Message, Worker, deliver};

/// What the launcher knows of its updates beside the list in use.
#[derive(Default)]
pub(super) struct News {
    checking: bool,
    /// How the last check ended.
    checked: Option<Checked>,
    /// When the last check ended, whatever it found; `None` before one.
    checked_at: Option<SystemTime>,
    /// A list was taken since the start: the kept one refused then counts no more.
    list_taken: bool,
    /// When the last of those lists came.
    list_taken_at: Option<SystemTime>,
    /// The offers the person took while a game ran, by version.
    waiting: Vec<(Offered, String)>,
    /// The offer whose yes could not be saved.
    unsaved: Option<Offered>,
    pub(super) launcher: Option<Download>,
    /// How the last download of a newer launcher ended, by its version.
    launcher_ended: Option<(String, Ended)>,
    /// Counts those downloads; only the one under way is listened to.
    pub(super) downloads: u64,
}

impl News {
    /// Whether a newer launcher is being downloaded now.
    pub(super) fn downloading(&self) -> bool {
        self.launcher.is_some()
    }
}

/// The newer launcher being downloaded.
pub(super) struct Download {
    pub(super) number: u64,
    pub(super) version: String,
    pub(super) cancel: Cancel,
    pub(super) percent: u8,
    /// The replacement has begun its swap: no cancel can stop it any more.
    pub(super) swapping: bool,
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
    /// The swap of a replacement is about to begin.
    Swapping,
    Ended(Box<LauncherEnd>),
}

/// How a click on the newer launcher ended.
pub(super) enum LauncherEnd {
    /// The copy into the download folder.
    Copied(Result<Got, LauncherError>),
    /// The replacement of the running file.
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
                // The builds were not checked with it: their next check asks on its own.
                #[cfg(any(target_os = "linux", windows))]
                {
                    self.larp_source.asked_with_updates = false;
                }
                if matches!(checked, Checked::New(_)) {
                    self.news.list_taken = true;
                    self.news.list_taken_at = Some((self.parts.clock)());
                    self.launcher_offer_changed();
                    self.versions_changed();
                }
                if !matches!(checked, Checked::AfterTheGame) {
                    self.news.checked_at = Some((self.parts.clock)());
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
        self.launcher_offer_changed();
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
    pub(super) fn game_underway(&self) -> bool {
        self.external_game.is_some() || self.job.as_ref().is_some_and(|job| job.kind.is_game())
    }

    /// macOS starts no game yet.
    #[cfg(not(any(target_os = "linux", windows)))]
    #[expect(clippy::unused_self, reason = "the other systems look at their game")]
    pub(super) fn game_underway(&self) -> bool {
        false
    }

    /// Whether the Storage page clears a part of the data folder now.
    #[cfg(any(target_os = "linux", windows))]
    pub(super) fn clear_underway(&self) -> bool {
        self.storage_stage().is_some()
    }

    /// macOS has no Storage page yet.
    #[cfg(not(any(target_os = "linux", windows)))]
    #[expect(clippy::unused_self, reason = "the other systems look at their clear")]
    pub(super) fn clear_underway(&self) -> bool {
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
                    notes,
                    size,
                    waits: self
                        .news
                        .waiting
                        .iter()
                        .any(|(waits, taken)| *waits == what && *taken == version),
                    cancels: false,
                    source_larp: false,
                    problem: (self.news.unsaved == Some(what))
                        .then(|| words::ANSWER_NOT_SAVED.to_owned()),
                    version,
                })
            })
            .collect()
    }

    /// The newer launcher among the updates of a running file that is not replaced: the version and
    /// its news, and the download into the download folder.
    pub(super) fn copy_notice(&mut self) -> Option<NewLauncher> {
        let updates = self.updates.clone()?;
        let Some(offer) = self.launcher_offer(&updates) else {
            return updates.launcher_without_file().map(|version| NewLauncher {
                version: Some(version),
                news: words::NO_LAUNCHER_FILE.to_owned(),
                line: None,
                failed: false,
                action: LauncherAction::None,
                enabled: true,
            });
        };
        let news = news_of(&updates, &offer.version);
        let version = offer.version.clone();
        let waits = self.settings_refusal().or_else(|| {
            self.clear_underway()
                .then(|| words::LAUNCHER_WAITS.to_owned())
        });
        let get = if self.game_underway() || waits.is_some() {
            LauncherAction::None
        } else {
            LauncherAction::Get(offer)
        };
        let ended = self.news.launcher_ended.as_ref();
        let (line, failed, action) = match (
            &self.news.launcher,
            ended
                .filter(|(of, _)| *of == version)
                .map(|(_, ended)| ended),
        ) {
            (Some(download), _) => (
                Some(words::getting_launcher(download.percent)),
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
            (None, _) if waits.is_some() => (waits, false, get),
            (None, Some(Ended::Failed(sentence))) => (Some(sentence.clone()), true, get),
            (None, None) => (None, false, get),
        };
        Some(NewLauncher {
            version: Some(version),
            news,
            line,
            failed,
            action,
            enabled: true,
        })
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

    /// When the last check ended, whatever it found: also when no server answered.
    pub(super) fn checked_at(&self) -> Option<SystemTime> {
        self.news.checked_at
    }

    /// When a host last answered a check, while no later check failed.
    pub(super) fn answered_at(&self) -> Option<SystemTime> {
        match self.news.checked {
            Some(Checked::UpToDate { at }) => Some(at),
            Some(Checked::New(_)) => self.news.list_taken_at,
            Some(Checked::Refused(_) | Checked::NoAnswer { .. } | Checked::AfterTheGame) | None => {
                None
            }
        }
    }

    /// Whether what the page offers nothing newer for is the newest there is.
    pub(super) fn offers_count(&self) -> bool {
        self.answered_at().is_some() && self.kept_refused().is_none() && self.stale().is_none()
    }

    pub(super) fn checking_updates(&self) -> bool {
        self.news.checking
    }

    /// The Updates page's sentences: what stands about the list in use, then what the last check
    /// brought or why it failed.
    pub(super) fn update_news(&self) -> Option<String> {
        let unknown = self.updates.as_ref().is_some_and(|updates| {
            updates.with_lists(|lists| {
                lists.current().left_out.iter().any(|entry| {
                    matches!(entry.part, "preset" | "fix")
                        && matches!(entry.why, Fault::UnknownSetting(_))
                })
            })
        });
        let checked = self.news.checked.as_ref().filter(|_| !self.news.checking);
        let outcome =
            checked.and_then(|checked| words::checked(checked, self.more.daily_update_check));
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

    /// The sentence beside Play about updates, once nothing else has one there.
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
            .or_else(|| {
                let taken = self.taken();
                let (what, version) = taken.first()?;
                Some(words::offer_taken(*what, version))
            })
    }

    /// What the next Play brings because the person took its offer. larp's official release comes
    /// only while it is the chosen build.
    #[cfg(any(target_os = "linux", windows))]
    pub(super) fn taken(&self) -> Vec<(Offered, String)> {
        let Some(updates) = &self.updates else {
            return Vec::new();
        };
        let maker = self
            .known_card
            .as_ref()
            .and_then(crate::engine::list::CardMaker::of);
        let next = updates.with_start(maker, |_, next| next);
        let larp = next
            .before
            .larp
            .and(next.larp)
            .filter(|_| self.more.build.is_none() && self.link_for_start().is_none())
            .map(|larp| (Offered::Larp, larp.version));
        let proton = next
            .before
            .proton
            .map(|_| (Offered::Proton, next.proton.version));
        larp.into_iter().chain(proton).collect()
    }

    /// Downloads the newer launcher the person clicked into the download folder beside the window,
    /// once the data folder it goes through is judged. A newer list may have offered another file
    /// since: then nothing is downloaded, and the page shows that one.
    pub(super) fn copy_launcher(&mut self, updates: Arc<Updates>, clicked: &LauncherOffer) {
        let same = updates.launcher_offer().is_some_and(|now| {
            now.version == clicked.version
                && now.size == clicked.size
                && now.sha256 == clicked.sha256
        });
        if !same {
            self.launcher_offer_changed();
            return;
        }
        let version = clicked.version.clone();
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
            swapping: false,
        });
        let sender = self.sender.clone();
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
            LauncherTold::Swapping => {
                download.swapping = true;
                return;
            }
            LauncherTold::Ended(ended) => *ended,
        };
        let version = download.version.clone();
        self.news.launcher = None;
        let got = match ended {
            LauncherEnd::Copied(got) => got,
            LauncherEnd::Replaced(result) => {
                self.launcher_replaced(result);
                return;
            }
        };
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

    /// Stops the download of the newer launcher: the person asked, a game starts, or its data
    /// folder is left.
    pub(super) fn cancel_launcher(&self) {
        if let Some(download) = &self.news.launcher {
            download.cancel.cancel();
        }
    }
}

/// The percent of a download's progress, as its line shows it.
pub(super) fn percent_of(progress: &fetch::Progress) -> u8 {
    match progress.step {
        fetch::Step::Downloading | fetch::Step::Waiting => {
            words::share_percent(progress.done, progress.total)
        }
        fetch::Step::Checking | fetch::Step::Unpacking => 100,
    }
}

/// The news of the launcher of `version` in the list in use; empty once the list names another.
pub(super) fn news_of(updates: &Updates, version: &str) -> String {
    updates
        .with_lists(|lists| {
            let launcher = lists.current().launcher.as_ref();
            launcher
                .filter(|launcher| launcher.version == version)
                .map(|launcher| launcher.news.clone())
        })
        .unwrap_or_default()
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
