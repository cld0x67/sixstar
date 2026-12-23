//! The builds Play can start, on Play's cards, its build sheet and the Builds page: larp's official
//! release, and the builds from their makers' releases that the signed list offers this computer.
//! Their installs, updates, removals and look-ups run beside the window, one install or removal at
//! a time and none of them while a job of Play's or a game started elsewhere runs; Play waits for
//! an install or removal under way.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;

use crate::engine::builds::{self, InstallError, Installed, LookupError, Release, Source};
use crate::engine::fetch::{self, Cancel};
use crate::engine::list::Build;
#[cfg(target_os = "linux")]
use crate::engine::list::{CardMaker, System};
use crate::engine::setup::Files;
#[cfg(target_os = "linux")]
use crate::engine::setup::OtherCards;
use crate::engine::state::DataFolder;
use crate::ui::screen::{BuildCard, BuildOffer, BuildRef, BuildSource, BuildWork, Builds};
use crate::ui::words;

use super::{Kind, Message, Unopened, Worker, deliver, progress_shown};

/// What a card showed an install or removal was asked for: the build's source and the data
/// folder its files go into.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Consent {
    source: Source,
    target: Option<PathBuf>,
}

/// Why a look-up, install or removal of a build failed, under its card; it belongs to the source
/// and install target it happened for.
#[derive(Clone, Debug)]
struct Problem {
    source: Source,
    target: Option<PathBuf>,
    sentence: String,
}

/// What the launcher knows of the builds beside the choice the settings keep.
#[derive(Default)]
pub(super) struct Shelf {
    /// What the data folder held when it was last looked at; `None` before the first answer.
    seen: Option<Seen>,
    /// Counts the looks at the data folder; only the last one's answer is taken.
    looks: u64,
    /// The newest release each look-up found, by the build's id, with the source it was found
    /// for: a list that changes the entry leaves it out.
    newest: BTreeMap<String, (Source, Release)>,
    /// Why the last look-up, install or removal of a build failed, by its id.
    problems: BTreeMap<String, Problem>,
    /// The builds the check under way has still to ask, by id, with their source and the build's
    /// stamp when the check started.
    looking: BTreeMap<String, (Consent, u64)>,
    /// The check of the repositories under way, by its number, with its cancel.
    check: Option<(u64, Cancel)>,
    work: Option<Work>,
    /// Counts the checks, installs and removals; only the one under way is listened to.
    started: u64,
    /// Counts the changes to each build's state; a check answer older than a change to its build
    /// is not applied.
    stamps: BTreeMap<String, u64>,
    /// The question on a card can remove only the installation the card showed.
    consents: BTreeMap<String, (u64, Consent, Option<Installed>)>,
    /// Counts the consent tokens made; a stale token never names a current card.
    consent_next: u64,
    /// The build sheet is open over Play's right column.
    sheet: bool,
}

impl Shelf {
    /// Whether an install or removal of a build is under way.
    pub(super) fn working(&self) -> bool {
        self.work.is_some()
    }
}

/// What the data folder holds of the builds.
pub(super) struct Seen {
    target: PathBuf,
    /// The version in use of each build that has one, by id.
    installed: BTreeMap<String, Installed>,
    /// The version of larp's official release that the next start uses, and whether it is there.
    official: Option<(String, bool)>,
}

/// The install or removal under way, with the build entry and consent it was accepted for.
struct Work {
    number: u64,
    build: Build,
    consent: Consent,
    /// The data folder it writes into: the launcher's own claim while it runs, so that the person
    /// can leave the folder and come back meanwhile.
    data: DataFolder,
    removing: bool,
    cancel: Cancel,
    /// How far its download is, once it began.
    progress: Option<fetch::Progress>,
}

impl Work {
    /// What a card, or the Builds page when no card can show it, shows of it.
    fn shown(&self) -> BuildWork {
        if self.removing {
            BuildWork::Removing
        } else {
            self.progress.map_or(BuildWork::Starting, |progress| {
                BuildWork::Installing(progress_shown(progress))
            })
        }
    }
}

/// What an install or removal tells the launcher's thread.
pub(super) enum Worked {
    /// The release the install takes, which a look-up found first.
    Found(Release),
    LookupFailed(LookupError),
    Progress(fetch::Progress),
    Installed(Result<Installed, InstallError>),
    Removed(Result<(), InstallError>),
}

impl Worker {
    // A failed query can keep the official package but cannot authorize a restricted build.
    #[cfg(target_os = "linux")]
    pub(super) fn current_build_card(&self) -> Option<&crate::engine::hardware::Card> {
        self.report.as_ref()?.card.as_ref()
    }

    /// A saved choice outside the current offer gets an unavailable card, not an exception.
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
            let maker = self.current_build_card().and_then(CardMaker::of);
            updates.with_lists(|lists| {
                lists
                    .current()
                    .builds
                    .iter()
                    .filter(|build| build.is_for(System::Linux, maker))
                    .cloned()
                    .collect()
            })
        }
    }

    /// The list's entry of a chosen build this computer is not offered, and why it is not: nothing
    /// is wrong while no system check has named the card, since it may still be offered.
    #[cfg(target_os = "linux")]
    fn unoffered_build(&self, id: &str) -> (Option<Build>, Option<String>) {
        let listed = self.updates.as_ref().and_then(|updates| {
            updates.with_lists(|lists| {
                lists
                    .current()
                    .builds
                    .iter()
                    .find(|build| build.id == id && build.systems.contains(&System::Linux))
                    .cloned()
            })
        });
        let Some(build) = listed else {
            return (None, Some(words::BUILD_NOT_LISTED.to_owned()));
        };
        let problem = self.report.as_ref().and_then(|report| {
            OtherCards::of(&build, report.card.as_ref())
                .map(|cards| words::build_for_other_cards(&cards))
        });
        (Some(build), problem)
    }

    /// The build the list in use offers for `id`, if it still offers it.
    fn offered(&self, id: &str) -> Option<Build> {
        self.offered_builds()
            .into_iter()
            .find(|build| build.id == id)
    }

    /// Whether the list in use still names the entry `source` was taken from.
    fn source_matches(&self, id: &str, source: &Source) -> bool {
        self.offered(id)
            .is_some_and(|build| Source::of(&build) == *source)
    }

    /// The name the signed list gives the build of this id; its id where the list names it no
    /// more.
    pub(super) fn build_name(&self, id: &str) -> String {
        self.offered_builds()
            .into_iter()
            .find(|build| build.id == id)
            .map_or_else(|| id.to_owned(), |build| build.name)
    }

    pub(super) fn build_target_changed(&mut self) {
        self.stop_build_check();
        self.shelf.seen = None;
        self.shelf.consents.clear();
        self.shelf.newest.clear();
        self.shelf.problems.clear();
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
        let sources = self.more.sources.clone();
        self.spawn("builds", move || {
            let installed = offered
                .iter()
                .filter_map(|build| {
                    let found = builds::installed(&data_folder, build)?;
                    Some((build.id.clone(), found))
                })
                .collect();
            #[cfg(target_os = "linux")]
            let files = Files::for_start(&updates, card.as_ref(), &proton, &sources);
            #[cfg(windows)]
            let files = Files::for_start(&updates, card.as_ref(), &sources);
            let official = files.ok().map(|files| {
                let there = fetch::is_complete(&data_folder, &files.larp);
                (files.larp.version, there)
            });
            deliver(
                &sender,
                Message::BuildsSeen(
                    look,
                    Seen {
                        target: data_folder,
                        installed,
                        official,
                    },
                ),
            );
        });
    }

    pub(super) fn builds_seen(&mut self, look: u64, seen: Seen) {
        if look == self.shelf.looks && Some(&seen.target) == self.data_folder().as_ref() {
            self.shelf.seen = Some(seen);
            self.files_looked_for();
        }
    }

    fn installed_build(&self, build: &Build) -> Option<&Installed> {
        let source = Source::of(build);
        if self.more.warned_sources.get(&build.id) != Some(&source) {
            return None;
        }
        let seen = self.shelf.seen.as_ref()?;
        let installed = seen.installed.get(&build.id)?;
        (installed.source == source.key() && Some(&seen.target) == self.data_folder().as_ref())
            .then_some(installed)
    }

    fn stamp(&self, id: &str) -> u64 {
        self.shelf.stamps.get(id).copied().unwrap_or(0)
    }

    fn bump_stamp(&mut self, id: &str) -> u64 {
        let next = self.stamp(id).wrapping_add(1);
        self.shelf.stamps.insert(id.to_owned(), next);
        next
    }

    /// What a consent for `build` is taken from now.
    fn consent_now(&self, build: &Build) -> Consent {
        Consent {
            source: Source::of(build),
            target: self.data_folder(),
        }
    }

    /// The token the card of `build` shows and has shown while its consent is unchanged.
    fn card_consent(&mut self, build: &Build) -> String {
        let now = self.consent_now(build);
        if let Some((token, stored, shown)) = self.shelf.consents.get(&build.id)
            && *stored == now
            && shown.as_ref() == self.installed_build(build)
        {
            return token.to_string();
        }
        self.shelf.consent_next = self.shelf.consent_next.wrapping_add(1);
        let token = self.shelf.consent_next;
        let shown = self.installed_build(build).cloned();
        self.shelf
            .consents
            .insert(build.id.clone(), (token, now, shown));
        token.to_string()
    }

    /// The build entry a consent was shown for, while it is still the build, its source and its
    /// install target that consent names.
    fn consented(&self, build: &BuildRef, consent: &str) -> Option<Build> {
        let BuildRef::Id(id) = build else {
            return None;
        };
        let entry = self.offered(id)?;
        let (token, stored, shown) = self.shelf.consents.get(id)?;
        (*stored == self.consent_now(&entry)
            && shown.as_ref() == self.installed_build(&entry)
            && token.to_string() == consent)
            .then_some(entry)
    }

    fn remember_newest(&mut self, id: &str, source: &Source, release: Release) {
        if self.source_matches(id, source) {
            self.shelf
                .newest
                .insert(id.to_owned(), (source.clone(), release));
        }
    }

    /// Whether the list still names the build and the install target a work was accepted for.
    fn work_current(&self, build: &Build, consent: &Consent) -> bool {
        let source = Source::of(build);
        self.source_matches(&build.id, &source) && self.consent_now(build) == *consent
    }

    /// Makes `build` the build Play starts, where it can start: larp's official release, which
    /// Play brings itself, or an installed build the list in use still names. The build sheet
    /// closes once the choice is good.
    pub(super) fn choose_build(&mut self, build: BuildRef) {
        #[cfg(windows)]
        if self.more.build.is_none() || self.builds_unavailable().is_some() {
            return;
        }
        let choice = match build {
            BuildRef::Official => None,
            BuildRef::Id(id) => {
                let Some(entry) = self.offered(&id) else {
                    return;
                };
                if self.installed_build(&entry).is_none() {
                    return;
                }
                Some(entry.id)
            }
        };
        self.shelf.sheet = false;
        if choice != self.more.build {
            self.more.build = choice;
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
        #[cfg(target_os = "linux")]
        if let Some(reason) = self.mod_work() {
            return Some(reason);
        }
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

    /// The data folder an install or removal under way writes into.
    pub(super) fn build_work_data(&self) -> Option<&DataFolder> {
        self.shelf.work.as_ref().map(|work| &work.data)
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
    fn judged_for(&mut self, build: &Build) -> Option<DataFolder> {
        self.save();
        let judged = self.state.as_mut()?.judge();
        match judged {
            Ok(data) => Some(data),
            Err(error) => {
                self.log("the data folder", &error);
                let sentence = words::start_error(&error, self.parts.home.as_deref());
                self.shelf.problems.insert(
                    build.id.clone(),
                    Problem {
                        source: Source::of(build),
                        target: self.data_folder(),
                        sentence,
                    },
                );
                None
            }
        }
    }

    /// Installs the newest release of the build, or updates it to that release, while the card's
    /// consent still names the build, its source and its install target. A build whose warning
    /// the person has not answered with install yet is installed only with `warned`.
    pub(super) fn install_build(&mut self, build: &BuildRef, consent: &str, warned: bool) {
        if self.builds_unavailable().is_some() || self.shelf.work.is_some() {
            return;
        }
        let Some(entry) = self.consented(build, consent) else {
            return;
        };
        let id = entry.id.clone();
        // The window asks first; an install that gets here unasked does nothing.
        let source = Source::of(&entry);
        let confirmed = self.more.warned_sources.get(&id) == Some(&source);
        if !warned && !confirmed {
            return;
        }
        self.bump_stamp(&id);
        let Some(data) = self.judged_for(&entry) else {
            return;
        };
        if !confirmed {
            self.more.warned_sources.insert(id.clone(), source.clone());
            self.touched = true;
            self.save();
        }
        self.shelf.problems.remove(&id);
        let known = self
            .shelf
            .newest
            .get(&id)
            .filter(|(stored, _)| *stored == source)
            .map(|(_, release)| release.clone());
        let number = self.next_build_number();
        let cancel = Cancel::default();
        let (look_up, install, sender) = (
            Arc::clone(&self.parts.look_up),
            Arc::clone(&self.parts.install_build),
            self.sender.clone(),
        );
        let work = Work {
            number,
            consent: self.consent_now(&entry),
            build: entry.clone(),
            data: data.clone(),
            removing: false,
            cancel: cancel.clone(),
            progress: None,
        };
        self.begin_build_work(work, move || {
            let tell = |worked| deliver(&sender, Message::BuildWorked(number, worked));
            let release = match known {
                Some(release) => release,
                None => match look_up(&entry, &cancel) {
                    Ok(release) => {
                        tell(Worked::Found(release.clone()));
                        release
                    }
                    Err(error) => {
                        drop(data);
                        tell(Worked::LookupFailed(error));
                        return;
                    }
                },
            };
            let installed = install(&data, &entry, &release, &cancel, &mut |progress| {
                tell(Worked::Progress(progress));
            });
            drop(data);
            tell(Worked::Installed(installed));
        });
    }

    /// Removes the installed build the person confirmed, while the card's consent still names
    /// it, its source and its install target; the choice of the build Play starts stays.
    pub(super) fn remove_build(&mut self, build: &BuildRef, consent: &str) {
        if self.builds_unavailable().is_some() || self.shelf.work.is_some() {
            return;
        }
        let Some(entry) = self.consented(build, consent) else {
            return;
        };
        let id = entry.id.clone();
        let Some(expected) = self.installed_build(&entry).cloned() else {
            return;
        };
        self.bump_stamp(&id);
        let Some(data) = self.judged_for(&entry) else {
            return;
        };
        self.shelf.problems.remove(&id);
        let number = self.next_build_number();
        let sender = self.sender.clone();
        let work = Work {
            number,
            consent: self.consent_now(&entry),
            build: entry.clone(),
            data: data.clone(),
            removing: true,
            cancel: Cancel::default(),
            progress: None,
        };
        self.begin_build_work(work, move || {
            let removed = builds::remove_confirmed(&data, &entry, &expected);
            drop(data);
            deliver(
                &sender,
                Message::BuildWorked(number, Worked::Removed(removed)),
            );
        });
    }

    fn next_build_number(&mut self) -> u64 {
        self.shelf.started = self.shelf.started.wrapping_add(1);
        self.shelf.started
    }

    /// Runs `run`, which does `work`, beside the window.
    fn begin_build_work(&mut self, work: Work, run: impl FnOnce() + Send + 'static) {
        let name = if work.removing {
            "build removal"
        } else {
            "build install"
        };
        match thread::Builder::new().name(name.to_owned()).spawn(run) {
            Ok(_) => self.shelf.work = Some(work),
            Err(error) => {
                self.log(&format!("the {name} thread"), &error);
                self.shelf.problems.insert(
                    work.build.id.clone(),
                    Problem {
                        source: Source::of(&work.build),
                        target: work.consent.target,
                        sentence: words::BUILD_FAULT.to_owned(),
                    },
                );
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
            .as_ref()
            .filter(|work| work.number == number)
        else {
            return;
        };
        let (build, consent) = (work.build.clone(), work.consent.clone());
        let (id, source) = (build.id.clone(), Source::of(&build));
        let current = self.work_current(&build, &consent);
        match worked {
            Worked::Found(release) => {
                if current {
                    self.remember_newest(&id, &source, release);
                }
            }
            Worked::Progress(progress) => {
                if let Some(work) = self.shelf.work.as_mut() {
                    work.progress = Some(progress);
                }
            }
            Worked::LookupFailed(error) => {
                self.shelf.work = None;
                self.bump_stamp(&id);
                if current {
                    self.lookup_failed(&id, &source, &error);
                } else if !matches!(error, LookupError::Cancelled) {
                    self.log("the look-up of a build", &error);
                }
            }
            Worked::Installed(installed) => {
                self.shelf.work = None;
                self.bump_stamp(&id);
                match installed {
                    Ok(installed) => {
                        if current {
                            self.shelf.problems.remove(&id);
                            if let Some(seen) = &mut self.shelf.seen {
                                seen.installed.insert(id, installed);
                            }
                            self.files_looked_for();
                        }
                    }
                    // The version before stays, and the card says what it said before.
                    Err(InstallError::Cancelled) => {}
                    Err(error) => {
                        self.log("the install of a build", &error);
                        if current {
                            let sentence = words::install_error(&error, &self.build_name(&id));
                            self.shelf.problems.insert(
                                id,
                                Problem {
                                    source,
                                    target: self.data_folder(),
                                    sentence,
                                },
                            );
                        }
                    }
                }
                self.look_at_builds();
            }
            Worked::Removed(removed) => {
                self.shelf.work = None;
                self.bump_stamp(&id);
                match removed {
                    Ok(()) => {
                        if current {
                            self.shelf.problems.remove(&id);
                            if let Some(seen) = &mut self.shelf.seen {
                                seen.installed.remove(&id);
                            }
                        }
                    }
                    Err(error) => {
                        self.log("the removal of a build", &error);
                        if current {
                            let sentence = words::remove_error(&error, &self.build_name(&id));
                            self.shelf.problems.insert(
                                id,
                                Problem {
                                    source,
                                    target: self.data_folder(),
                                    sentence,
                                },
                            );
                        }
                    }
                }
                self.look_at_builds();
            }
        }
    }

    /// Why a look-up of the build `id` found nothing to offer, under its card while the list
    /// still names the source it was asked for.
    fn lookup_failed(&mut self, id: &str, source: &Source, error: &LookupError) {
        if matches!(error, LookupError::Cancelled) {
            return;
        }
        self.log("the look-up of a build", error);
        if !self.source_matches(id, source) {
            return;
        }
        // A cached older package is not a substitute for a release we could not select.
        if error.withdraws_offer() {
            self.shelf.newest.remove(id);
        }
        let sentence = words::lookup_error(error, &self.build_name(id));
        self.shelf.problems.insert(
            id.to_owned(),
            Problem {
                source: source.clone(),
                target: self.data_folder(),
                sentence,
            },
        );
    }

    /// Asks each offered build's repository for its newest release, one after the other beside the
    /// window.
    pub(super) fn check_builds(&mut self) {
        if self.builds_unavailable().is_some()
            || self.shelf.check.is_some()
            || self.shelf.work.is_some()
        {
            return;
        }
        let offered = self.offered_builds();
        if offered.is_empty() {
            return;
        }
        let looking = offered
            .iter()
            .map(|build| {
                let id = build.id.clone();
                let stamp = self.stamp(&id);
                (id, (self.consent_now(build), stamp))
            })
            .collect();
        let number = self.next_build_number();
        let cancel = Cancel::default();
        let (look_up, sender) = (Arc::clone(&self.parts.look_up), self.sender.clone());
        let check = {
            let cancel = cancel.clone();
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
                self.shelf.looking = looking;
                for id in self.shelf.looking.keys() {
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
        repository: &str,
        answer: Result<Release, LookupError>,
    ) {
        if self.shelf.check.as_ref().map(|(check, _)| *check) != Some(number) {
            return;
        }
        let Some((consent, baseline)) = self.shelf.looking.remove(&id) else {
            return;
        };
        let source = consent.source;
        if source.repository != repository || consent.target != self.data_folder() {
            return;
        }
        let fresh = self.stamp(&id) == baseline && self.source_matches(&id, &source);
        match answer {
            Ok(release) => {
                if fresh {
                    self.shelf.problems.remove(&id);
                    self.shelf.newest.insert(id, (source, release));
                }
            }
            Err(error) => {
                if fresh {
                    self.lookup_failed(&id, &source, &error);
                } else if !matches!(error, LookupError::Cancelled) {
                    self.log("the look-up of a build", &error);
                }
            }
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
        let target = self.data_folder();
        let mut consents = vec![String::new()];
        for build in &offered {
            consents.push(self.card_consent(build));
        }
        let seen = self.shelf.seen.as_ref();
        let official = seen.and_then(|seen| seen.official.clone());
        let mut cards = vec![BuildCard::official(
            official.as_ref().map(|(version, _)| version.clone()),
            official.is_some_and(|(_, there)| there),
        )];
        let mut ids = vec![None];
        let mut work_shown = false;
        for build in &offered {
            let source = Source::of(build);
            let installed = self.installed_build(build);
            let offer = self
                .shelf
                .newest
                .get(&build.id)
                .filter(|(stored, _)| *stored == source)
                .and_then(|(_, release)| builds::offer(release, installed))
                .map(|offer| BuildOffer {
                    version: offer.version,
                    size: offer.size,
                });
            let work = match &self.shelf.work {
                Some(work)
                    if work.build.id == build.id
                        && Source::of(&work.build) == source
                        && work.consent.target == target =>
                {
                    work_shown = true;
                    Some(work.shown())
                }
                _ => self
                    .shelf
                    .looking
                    .get(&build.id)
                    .is_some_and(|(asked, baseline)| {
                        asked.source == source
                            && asked.target == target
                            && *baseline == self.stamp(&build.id)
                    })
                    .then_some(BuildWork::LookingUp),
            };
            cards.push(BuildCard {
                id: BuildRef::Id(build.id.clone()),
                name: build.name.clone(),
                line: build.line.clone(),
                source: BuildSource::Maker,
                version: installed.map(|installed| installed.version.clone()),
                installed: installed.is_some(),
                offer,
                ask_first: self.more.warned_sources.get(&build.id) != Some(&source),
                work,
                problem: self
                    .shelf
                    .problems
                    .get(&build.id)
                    .filter(|problem| problem.source == source && problem.target == target)
                    .map(|problem| problem.sentence.clone()),
            });
            ids.push(Some(build.id.clone()));
        }
        // A chosen build that this computer is not offered still shows as the one Play starts, so
        // that Play is never taken to start another.
        if let Some(id) = &self.more.build
            && !ids.iter().flatten().any(|known| known == id)
        {
            #[cfg(target_os = "linux")]
            let (listed, problem) = self.unoffered_build(id);
            #[cfg(windows)]
            let (listed, problem) = (None::<Build>, Some(words::BUILD_NOT_LISTED.to_owned()));
            let (name, line) = listed.map_or_else(
                || (id.clone(), String::new()),
                |build| (build.name, build.line),
            );
            cards.push(BuildCard {
                id: BuildRef::Id(id.clone()),
                name,
                line,
                source: BuildSource::Unlisted,
                version: None,
                installed: false,
                offer: None,
                ask_first: false,
                work: None,
                problem,
            });
            ids.push(Some(id.clone()));
            consents.push(String::new());
        }
        let chosen = ids
            .iter()
            .position(|known| *known == self.more.build)
            .unwrap_or(0);
        let busy = self.shelf.work.is_some();
        let hidden_work = if busy && !work_shown {
            self.shelf.work.as_ref().map(Work::shown)
        } else {
            None
        };
        let unavailable = self
            .builds_unavailable()
            .or_else(|| hidden_work.map(|_| words::BUILD_WORK_UNDERWAY.to_owned()));
        Builds {
            cards,
            consents,
            chosen,
            sheet: self.shelf.sheet,
            unavailable,
            checking: self.shelf.check.is_some(),
            busy,
            hidden_work,
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "../../../tests/unit/launcher/builds.rs"]
mod tests;
