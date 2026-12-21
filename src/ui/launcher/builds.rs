//! The builds Play can start, on Play's cards, its build sheet and the Builds page: larp's official
//! release, and the builds from their makers' releases that the signed list offers this computer.
//! Their installs, updates, removals and look-ups run beside the window, one install or removal at
//! a time and none of them while a job of Play's or a game started elsewhere runs; Play waits for
//! an install or removal under way.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::thread;

use crate::engine::builds::{self, InstallError, Installed, LookupError, Release};
use crate::engine::fetch::{self, Cancel};
use crate::engine::list::Build;
#[cfg(target_os = "linux")]
use crate::engine::list::{CardMaker, System};
use crate::engine::setup::Files;
use crate::engine::state::DataFolder;
use crate::ui::screen::{BuildCard, BuildOffer, BuildSource, BuildWork, Builds};
use crate::ui::words;

use super::{Kind, Message, Unopened, Worker, deliver, progress_shown};

/// What the launcher knows of the builds beside the choice the settings keep.
#[derive(Default)]
pub(super) struct Shelf {
    /// What the data folder held when it was last looked at; `None` before the first answer.
    seen: Option<Seen>,
    /// Counts the looks at the data folder; only the last one's answer is taken.
    looks: u64,
    /// The newest release each look-up found, by the build's id, with the repository it was found
    /// in: a list that moves the build elsewhere leaves it out.
    newest: BTreeMap<String, (String, Release)>,
    /// Why the last look-up, install or removal of a build failed, by its id.
    problems: BTreeMap<String, String>,
    /// The builds whose repository the check under way has still to ask, by id.
    looking: BTreeSet<String>,
    /// The check of the repositories under way, by its number, with its cancel.
    check: Option<(u64, Cancel)>,
    work: Option<Work>,
    /// Counts the checks, installs and removals; only the one under way is listened to.
    started: u64,
    /// The build each card stood for when it was last shown, `None` for larp's official release:
    /// an index the window hands in names one of them.
    cards: Vec<Option<String>>,
    /// The build sheet is open over Play's right column.
    sheet: bool,
}

/// What the data folder holds of the builds.
pub(super) struct Seen {
    /// The version in use of each build that has one, by id.
    installed: BTreeMap<String, Installed>,
    /// The version of larp's official release that the next start uses, and whether it is there.
    official: Option<(String, bool)>,
}

/// The install or removal under way.
struct Work {
    number: u64,
    id: String,
    removing: bool,
    cancel: Cancel,
    /// How far its download is, once it began.
    progress: Option<fetch::Progress>,
}

/// What an install or removal tells the launcher's thread.
pub(super) enum Worked {
    /// The release the install takes, which a look-up found first: with its repository.
    Found(String, Release),
    LookupFailed(LookupError),
    Progress(fetch::Progress),
    Installed(Result<Installed, InstallError>),
    Removed(Result<(), InstallError>),
}

impl Worker {
    /// The builds of the list in use that this computer is offered, in the list's order, and the
    /// chosen one wherever the list names it.
    fn offered_builds(&self) -> Vec<Build> {
        let Some(updates) = &self.updates else {
            return Vec::new();
        };
        #[cfg(windows)]
        {
            let _ = updates;
            Vec::new()
        }
        #[cfg(target_os = "linux")]
        {
            let maker = self.known_card.as_ref().and_then(CardMaker::of);
            let chosen = self.more.build.as_deref();
            updates.with_lists(|lists| {
                lists
                    .current()
                    .builds
                    .iter()
                    .filter(|build| {
                        build.is_for(System::Linux, maker) || Some(build.id.as_str()) == chosen
                    })
                    .cloned()
                    .collect()
            })
        }
    }

    /// The name the signed list gives the build of this id; its id where the list names it no
    /// more.
    pub(super) fn build_name(&self, id: &str) -> String {
        self.offered_builds()
            .into_iter()
            .find(|build| build.id == id)
            .map_or_else(|| id.to_owned(), |build| build.name)
    }

    /// Looks beside the window at what the data folder holds of the builds.
    pub(super) fn look_at_builds(&mut self) {
        let (Some(data_folder), Some(updates)) = (self.data_folder(), self.updates.clone()) else {
            return;
        };
        let offered = self.offered_builds();
        self.shelf.looks = self.shelf.looks.wrapping_add(1);
        let (look, sender) = (self.shelf.looks, self.sender.clone());
        let card = self.known_card.clone();
        #[cfg(target_os = "linux")]
        let proton = self.more.proton.clone();
        self.spawn("builds", move || {
            let installed = offered
                .iter()
                .filter_map(|build| {
                    let found = builds::installed(&data_folder, build)?;
                    Some((build.id.clone(), found))
                })
                .collect();
            #[cfg(target_os = "linux")]
            let official = Files::for_start(&updates, card.as_ref(), &proton)
                .ok()
                .map(|files| {
                    let there = fetch::is_complete(&data_folder, &files.larp);
                    (files.larp.version, there)
                });
            #[cfg(windows)]
            let official = Files::for_start(&updates, card.as_ref()).ok().map(|files| {
                let there = fetch::is_complete(&data_folder, &files.larp);
                (files.larp.version, there)
            });
            deliver(
                &sender,
                Message::BuildsSeen(
                    look,
                    Seen {
                        installed,
                        official,
                    },
                ),
            );
        });
    }

    pub(super) fn builds_seen(&mut self, look: u64, seen: Seen) {
        if look == self.shelf.looks {
            self.shelf.seen = Some(seen);
        }
    }

    fn is_installed(&self, id: &str) -> bool {
        self.shelf
            .seen
            .as_ref()
            .is_some_and(|seen| seen.installed.contains_key(id))
    }

    /// The id of the build from its maker's release on the card at `index`; `None` for larp's
    /// official release and past the last card.
    fn maker_card(&self, index: usize) -> Option<String> {
        self.shelf.cards.get(index).cloned().flatten()
    }

    /// Makes the card at `index` the build Play starts, where it can start: larp's official
    /// release, which Play brings itself, or an installed build. The build sheet closes.
    pub(super) fn choose_build(&mut self, index: usize) {
        let Some(card) = self.shelf.cards.get(index).cloned() else {
            return;
        };
        if card.as_deref().is_some_and(|id| !self.is_installed(id)) {
            return;
        }
        self.shelf.sheet = false;
        if card != self.more.build {
            self.more.build = card;
            self.touched = true;
            self.save();
            // What the first Play downloads changed with it.
            self.start_check();
        }
    }

    pub(super) fn open_build_sheet(&mut self) {
        self.shelf.sheet = true;
    }

    pub(super) fn close_build_sheet(&mut self) {
        self.shelf.sheet = false;
    }

    /// Why nothing can be installed, updated, removed or looked up now.
    pub(super) fn builds_unavailable(&self) -> Option<String> {
        let running = self
            .job
            .as_ref()
            .is_some_and(|job| job.kind == Kind::Game && job.started.is_some());
        if running || self.external_game.is_some() {
            return Some(words::BUILDS_WHILE_PLAYING.to_owned());
        }
        if self.state.is_none()
            && let Some(Unopened::DataFolder(sentence) | Unopened::Other(sentence)) =
                &self.state_problem
        {
            return Some(sentence.clone());
        }
        match &self.job {
            #[cfg(target_os = "linux")]
            Some(job) if job.kind == Kind::Winecfg => Some(words::WINECFG_OPEN.to_owned()),
            #[cfg(target_os = "linux")]
            Some(job) if job.kind == Kind::Reset => Some(words::WINDOWS_FOLDER.to_owned()),
            Some(_) => Some(words::BUILDS_WHILE_SETTING_UP.to_owned()),
            None => None,
        }
    }

    /// Why Play waits: an install or removal of a build under way.
    pub(super) fn build_work_underway(&self) -> Option<String> {
        self.shelf
            .work
            .is_some()
            .then(|| words::BUILD_WORK_UNDERWAY.to_owned())
    }

    /// The data folder judged against both game paths as they are now, for an install or removal
    /// to write into; else why it cannot be, under the build's card.
    fn judged_for(&mut self, id: &str) -> Option<DataFolder> {
        self.save();
        let judged = self.state.as_mut()?.judge();
        match judged {
            Ok(data) => Some(data),
            Err(error) => {
                self.log("the data folder", &error);
                let sentence = words::start_error(&error, self.parts.home.as_deref());
                self.shelf.problems.insert(id.to_owned(), sentence);
                None
            }
        }
    }

    /// Installs the newest release of the card's build, or updates it to that release. A build
    /// whose warning the person has not answered with install yet is installed only with `warned`.
    pub(super) fn install_build(&mut self, index: usize, warned: bool) {
        if self.builds_unavailable().is_some() || self.shelf.work.is_some() {
            return;
        }
        let Some(id) = self.maker_card(index) else {
            return;
        };
        let Some(build) = self
            .offered_builds()
            .into_iter()
            .find(|build| build.id == id)
        else {
            return;
        };
        // The window asks first; an install that gets here unasked does nothing.
        if !warned && !self.more.warned_builds.contains(&id) {
            return;
        }
        let Some(data) = self.judged_for(&id) else {
            return;
        };
        if self.more.warned_builds.insert(id.clone()) {
            self.touched = true;
            self.save();
        }
        self.shelf.problems.remove(&id);
        let known = self
            .shelf
            .newest
            .get(&id)
            .filter(|(repository, _)| *repository == build.repository)
            .map(|(_, release)| release.clone());
        let number = self.next_build_number();
        let cancel = Cancel::default();
        let (look_up, install, sender) = (
            Arc::clone(&self.parts.look_up),
            Arc::clone(&self.parts.install_build),
            self.sender.clone(),
        );
        let work = {
            let cancel = cancel.clone();
            move || {
                let tell = |worked| deliver(&sender, Message::BuildWorked(number, worked));
                let release = match known {
                    Some(release) => release,
                    None => match look_up(&build, &cancel) {
                        Ok(release) => {
                            tell(Worked::Found(build.repository.clone(), release.clone()));
                            release
                        }
                        Err(error) => {
                            drop(data);
                            tell(Worked::LookupFailed(error));
                            return;
                        }
                    },
                };
                let installed = install(&data, &build, &release, &cancel, &mut |progress| {
                    tell(Worked::Progress(progress));
                });
                drop(data);
                tell(Worked::Installed(installed));
            }
        };
        self.begin_build_work(number, id, false, cancel, work);
    }

    /// Removes the card's installed build, which the person confirmed; the choice of the build
    /// Play starts stays.
    pub(super) fn remove_build(&mut self, index: usize) {
        if self.builds_unavailable().is_some() || self.shelf.work.is_some() {
            return;
        }
        let Some(id) = self.maker_card(index) else {
            return;
        };
        if !self.is_installed(&id) {
            return;
        }
        let Some(data) = self.judged_for(&id) else {
            return;
        };
        self.shelf.problems.remove(&id);
        let number = self.next_build_number();
        let sender = self.sender.clone();
        let work = {
            let id = id.clone();
            move || {
                let removed = builds::remove(&data, &id);
                drop(data);
                deliver(
                    &sender,
                    Message::BuildWorked(number, Worked::Removed(removed)),
                );
            }
        };
        self.begin_build_work(number, id, true, Cancel::default(), work);
    }

    fn next_build_number(&mut self) -> u64 {
        self.shelf.started = self.shelf.started.wrapping_add(1);
        self.shelf.started
    }

    fn begin_build_work(
        &mut self,
        number: u64,
        id: String,
        removing: bool,
        cancel: Cancel,
        work: impl FnOnce() + Send + 'static,
    ) {
        let name = if removing {
            "build removal"
        } else {
            "build install"
        };
        match thread::Builder::new().name(name.to_owned()).spawn(work) {
            Ok(_) => {
                self.shelf.work = Some(Work {
                    number,
                    id,
                    removing,
                    cancel,
                    progress: None,
                });
            }
            Err(error) => {
                self.log(&format!("the {name} thread"), &error);
                self.shelf
                    .problems
                    .insert(id, words::BUILD_FAULT.to_owned());
            }
        }
    }

    /// Stops the install under way; what it brought so far is not used.
    pub(super) fn cancel_build(&self) {
        if let Some(work) = &self.shelf.work {
            work.cancel.cancel();
        }
    }

    /// What the install or removal of this number told.
    pub(super) fn build_worked(&mut self, number: u64, worked: Worked) {
        let Some(work) = self
            .shelf
            .work
            .as_mut()
            .filter(|work| work.number == number)
        else {
            return;
        };
        let id = work.id.clone();
        match worked {
            Worked::Found(repository, release) => {
                self.shelf.newest.insert(id, (repository, release));
            }
            Worked::Progress(progress) => work.progress = Some(progress),
            Worked::LookupFailed(error) => {
                self.shelf.work = None;
                self.lookup_failed(&id, &error);
            }
            Worked::Installed(installed) => {
                self.shelf.work = None;
                match installed {
                    Ok(installed) => {
                        if let Some(seen) = &mut self.shelf.seen {
                            seen.installed.insert(id, installed);
                        }
                    }
                    // The version before stays, and the card says what it said before.
                    Err(InstallError::Cancelled) => {}
                    Err(error) => {
                        self.log("the install of a build", &error);
                        let sentence = words::install_error(&error, &self.build_name(&id));
                        self.shelf.problems.insert(id, sentence);
                    }
                }
                self.look_at_builds();
            }
            Worked::Removed(removed) => {
                self.shelf.work = None;
                match removed {
                    Ok(()) => {
                        if let Some(seen) = &mut self.shelf.seen {
                            seen.installed.remove(&id);
                        }
                    }
                    Err(error) => {
                        self.log("the removal of a build", &error);
                        let sentence = words::remove_error(&error, &self.build_name(&id));
                        self.shelf.problems.insert(id, sentence);
                    }
                }
                self.look_at_builds();
            }
        }
    }

    /// Why a look-up of the build `id` found nothing to offer, under its card; the release found
    /// before stays.
    fn lookup_failed(&mut self, id: &str, error: &LookupError) {
        if matches!(error, LookupError::Cancelled) {
            return;
        }
        self.log("the look-up of a build", error);
        let sentence = words::lookup_error(error, &self.build_name(id));
        self.shelf.problems.insert(id.to_owned(), sentence);
    }

    /// Asks each offered build's repository for its newest release, one after the other beside the
    /// window.
    pub(super) fn check_builds(&mut self) {
        if self.builds_unavailable().is_some() || self.shelf.check.is_some() {
            return;
        }
        let offered = self.offered_builds();
        if offered.is_empty() {
            return;
        }
        let number = self.next_build_number();
        let cancel = Cancel::default();
        let (look_up, sender) = (Arc::clone(&self.parts.look_up), self.sender.clone());
        let check = {
            let cancel = cancel.clone();
            let offered = offered.clone();
            move || {
                for build in offered {
                    if cancel.is_cancelled() {
                        break;
                    }
                    let answer = look_up(&build, &cancel);
                    deliver(
                        &sender,
                        Message::LookedUp(number, build.id, build.repository, answer),
                    );
                }
                deliver(&sender, Message::BuildsChecked(number));
            }
        };
        match thread::Builder::new()
            .name("build check".to_owned())
            .spawn(check)
        {
            Ok(_) => {
                self.shelf.check = Some((number, cancel));
                self.shelf.looking = offered.into_iter().map(|build| build.id).collect();
                for id in &self.shelf.looking {
                    self.shelf.problems.remove(id);
                }
            }
            Err(error) => self.log("the build check thread", &error),
        }
    }

    /// What a look-up of the check of this number answered for the build `id`.
    pub(super) fn looked_up(
        &mut self,
        number: u64,
        id: String,
        repository: String,
        answer: Result<Release, LookupError>,
    ) {
        if self.shelf.check.as_ref().map(|(check, _)| *check) != Some(number) {
            return;
        }
        self.shelf.looking.remove(&id);
        match answer {
            Ok(release) => {
                self.shelf.problems.remove(&id);
                self.shelf.newest.insert(id, (repository, release));
            }
            Err(error) => self.lookup_failed(&id, &error),
        }
    }

    pub(super) fn builds_checked(&mut self, number: u64) {
        if self.shelf.check.as_ref().map(|(check, _)| *check) == Some(number) {
            self.shelf.check = None;
            self.shelf.looking.clear();
        }
    }

    /// Ends the check under way: a game is about to run.
    pub(super) fn stop_build_check(&mut self) {
        if let Some((_, cancel)) = self.shelf.check.take() {
            cancel.cancel();
        }
        self.shelf.looking.clear();
    }

    /// The builds as the cards show them, and which one Play starts.
    pub(super) fn builds_shown(&mut self) -> Builds {
        let offered = self.offered_builds();
        let seen = self.shelf.seen.as_ref();
        let official = seen.and_then(|seen| seen.official.clone());
        let mut cards = vec![BuildCard::official(
            official.as_ref().map(|(version, _)| version.clone()),
            official.is_some_and(|(_, there)| there),
        )];
        let mut ids = vec![None];
        for build in &offered {
            let installed = seen.and_then(|seen| seen.installed.get(&build.id));
            let offer = self
                .shelf
                .newest
                .get(&build.id)
                .filter(|(repository, _)| *repository == build.repository)
                .and_then(|(_, release)| builds::offer(release, installed))
                .map(|offer| BuildOffer {
                    version: offer.version,
                    size: offer.size,
                });
            let work = match &self.shelf.work {
                Some(work) if work.id == build.id => Some(if work.removing {
                    BuildWork::Removing
                } else {
                    work.progress.map_or(BuildWork::Starting, |progress| {
                        BuildWork::Installing(progress_shown(progress))
                    })
                }),
                _ => self
                    .shelf
                    .looking
                    .contains(&build.id)
                    .then_some(BuildWork::LookingUp),
            };
            cards.push(BuildCard {
                name: build.name.clone(),
                line: build.line.clone(),
                source: BuildSource::Maker,
                version: installed.map(|installed| installed.version.clone()),
                installed: installed.is_some(),
                offer,
                ask_first: !self.more.warned_builds.contains(&build.id),
                work,
                problem: self.shelf.problems.get(&build.id).cloned(),
            });
            ids.push(Some(build.id.clone()));
        }
        // A chosen build that the list names no more still shows as the one Play starts, so that
        // Play is never taken to start another.
        if let Some(id) = &self.more.build
            && !ids.iter().flatten().any(|known| known == id)
        {
            cards.push(BuildCard {
                name: id.clone(),
                line: String::new(),
                source: BuildSource::Unlisted,
                version: None,
                installed: false,
                offer: None,
                ask_first: false,
                work: None,
                problem: Some(words::BUILD_NOT_LISTED.to_owned()),
            });
            ids.push(Some(id.clone()));
        }
        let chosen = ids
            .iter()
            .position(|known| *known == self.more.build)
            .unwrap_or(0);
        self.shelf.cards = ids;
        Builds {
            cards,
            chosen,
            sheet: self.shelf.sheet,
            unavailable: self.builds_unavailable(),
            checking: self.shelf.check.is_some(),
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "../../../tests/unit/launcher/builds.rs"]
mod tests;
