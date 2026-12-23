//! What the update check found, the versions the person can take, and the newer launcher's
//! download. The hosts are asked on the update thread, and nothing here waits for one; none of it
//! uses the network while a game runs.

use std::path::PathBuf;

use crate::engine::fetch::{self, Cancel};
use crate::engine::list::{Fault, Refused};
use crate::engine::update::{Checked, Event, Got, LauncherError, Offer, Part, Updates};
use crate::ui::screen::{self, LauncherAction, NewLauncher, Offered};
use crate::ui::words;

use super::{Message, Worker, deliver};

/// What the launcher knows of its updates beside the list in use.
#[derive(Default)]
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
}

impl News {
    /// Whether a newer launcher is being downloaded now.
    pub(super) fn downloading(&self) -> bool {
        self.launcher.is_some()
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
    Ended(Result<Got, LauncherError>),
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

    /// Whether the Storage page clears a part of the data folder now.
    #[cfg(any(target_os = "linux", windows))]
    fn clear_underway(&self) -> bool {
        self.storage_stage().is_some()
    }

    /// macOS has no Storage page yet.
    #[cfg(not(any(target_os = "linux", windows)))]
    #[expect(clippy::unused_self, reason = "the other systems look at their clear")]
    fn clear_underway(&self) -> bool {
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
                    cancels: false,
                    source_larp: false,
                    problem: (self.news.unsaved == Some(what))
                        .then(|| words::ANSWER_NOT_SAVED.to_owned()),
                    version,
                })
            })
            .collect()
    }

    /// The newer launcher the list names, and how its download stands.
    pub(super) fn new_launcher_shown(&self) -> Option<NewLauncher> {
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
            });
        };
        let clearing = self.clear_underway();
        let get = if self.game_underway() || clearing {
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
            (None, _) if clearing => (Some(words::LAUNCHER_WAITS.to_owned()), false, get),
            (None, Some(Ended::Failed(sentence))) => (Some(sentence.clone()), true, get),
            (None, None) => (None, false, get),
        };
        Some(NewLauncher {
            sentence: words::new_launcher(&version, &news),
            line,
            failed,
            action,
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
            // Whatever the page offers counts, the link's larp too: no "all up to date" stands
            // above an offer or while its download runs.
            let waiting = !self.source_offers(self.offers_shown()).is_empty()
                || self.new_launcher_shown().is_some();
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
            .or_else(|| self.taken())
            .or_else(|| {
                self.updates
                    .as_ref()?
                    .offers()
                    .into_iter()
                    .find_map(|offer| match offer {
                        Offer::Launcher { to, news, .. } => Some(words::new_launcher(&to, &news)),
                        Offer::Larp { .. } | Offer::Proton { .. } => None,
                    })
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
            .filter(|_| self.more.build.is_none() && self.link_for_start().is_none())
            .map(|larp| words::offer_taken(Offered::Larp, &larp.version));
        larp.or_else(|| {
            next.before
                .proton
                .map(|_| words::offer_taken(Offered::Proton, &next.proton.version))
        })
    }

    /// Downloads the newer launcher beside the window, once the data folder it goes through is
    /// judged. Never beside a clear, which deletes what a cut-off download left.
    pub(super) fn get_launcher(&mut self) {
        if self.game_underway() || self.clear_underway() || self.news.launcher.is_some() {
            return;
        }
        let Some(updates) = self.updates.clone() else {
            return;
        };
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
        self.spawn("new launcher", move || {
            let mut said = 0;
            let got = updates.get_launcher(&data, &folder, &cancel, &mut |progress| {
                let percent = match progress.step {
                    fetch::Step::Downloading | fetch::Step::Waiting => {
                        words::share_percent(progress.done, progress.total)
                    }
                    fetch::Step::Checking | fetch::Step::Unpacking => 100,
                };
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
                Message::NewLauncher(number, LauncherTold::Ended(got)),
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
        let got = match told {
            LauncherTold::Progress(percent) => {
                download.percent = percent;
                return;
            }
            LauncherTold::Ended(got) => got,
        };
        let version = download.version.clone();
        self.news.launcher = None;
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
