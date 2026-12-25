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
use crate::engine::hardware::Maker;
use crate::engine::list::{Build, CardMaker};
use crate::engine::setup::{self, Files, OtherCards};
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
    /// The larp of the repository link the settings name: its repository and its installed
    /// version, when one is set on Linux.
    link: Option<(String, Option<Installed>)>,
    /// Installations no list or setting names any more, such as a removed link's larp or a chosen
    /// build that left the list: each keeps the name it was installed under and is removable as
    /// any build is.
    leftovers: Vec<builds::Unlisted>,
}

/// The key a build's card, consent, problem and work answer under: its id, or the source of a
/// larp from a repository, which is never a build of the signed list.
fn card_key(build: &Build) -> String {
    if builds::is_repository_larp_build(build) {
        format!("source:{}", build.repository)
    } else {
        build.id.clone()
    }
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
    pub(super) fn current_build_card(&self) -> Option<&crate::engine::hardware::Card> {
        self.report.as_ref()?.card.as_ref()
    }

    /// A saved choice outside the current offer gets an unavailable card, not an exception.
    fn offered_builds(&self) -> Vec<Build> {
        let Some(updates) = &self.updates else {
            return Vec::new();
        };
        let maker = self.current_build_card().and_then(CardMaker::of);
        updates.with_lists(|lists| {
            lists
                .current()
                .builds
                .iter()
                .filter(|build| build.is_for(builds::THIS_SYSTEM, maker))
                .cloned()
                .collect()
        })
    }

    /// The list's entry of a chosen build this computer is not offered, and why it is not: nothing
    /// is wrong while no system check has named the card, since it may still be offered.
    fn unoffered_build(&self, id: &str) -> (Option<Build>, Option<String>) {
        let listed = self.updates.as_ref().and_then(|updates| {
            updates.with_lists(|lists| {
                lists
                    .current()
                    .builds
                    .iter()
                    .find(|build| build.id == id && build.systems.contains(&builds::THIS_SYSTEM))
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
        if let Some(build) = self.link_build()
            && card_key(&build) == id
            && Source::of(&build) == *source
        {
            return true;
        }
        if let Some(build) = self.leftover_build(id)
            && Source::of(&build) == *source
        {
            return true;
        }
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

    /// The name a build is shown by on the Getting ready list and the run: the larp of a
    /// repository link by its host and owner, every other by its list name.
    pub(super) fn larp_build_name(
        &self,
        installed: &Installed,
        data_folder: &std::path::Path,
    ) -> String {
        if builds::is_repository_larp(installed) {
            #[cfg(target_os = "linux")]
            return builds::repository_of(data_folder, installed).map_or_else(
                || words::LARP_YOUR_REPOSITORY.to_owned(),
                |repository| words::larp_card_name(&repository),
            );
            #[cfg(not(target_os = "linux"))]
            let _ = data_folder;
        }
        self.build_name(&installed.id)
    }

    /// The larp build the repository link in the settings names, on Linux alone: there it takes
    /// larp's official card; on other systems a larp from a repository cannot start yet.
    pub(super) fn link_build(&self) -> Option<Build> {
        #[cfg(target_os = "linux")]
        {
            let link = self.more.sources.valid_larp_repository()?;
            builds::larp_build(link).ok()
        }
        #[cfg(not(target_os = "linux"))]
        {
            None
        }
    }

    /// The name a build's own failure sentences call it by: the larp from a repository names its
    /// source, every other its list name.
    fn shown_build_name(&self, build: &Build) -> String {
        if builds::is_repository_larp_build(build) {
            words::larp_build_label(&build.repository)
        } else {
            self.build_name(&build.id)
        }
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
        let link = self.link_build();
        self.shelf.looks = self.shelf.looks.wrapping_add(1);
        let (look, sender) = (self.shelf.looks, self.sender.clone());
        let card = self.known_card.clone();
        let settings = self.more.clone();
        self.spawn("builds", move || {
            let installed = offered
                .iter()
                .filter_map(|build| {
                    let found = builds::installed(&data_folder, build)?;
                    Some((build.id.clone(), found))
                })
                .collect();
            #[cfg(target_os = "linux")]
            let files = Files::for_start_official(&updates, card.as_ref(), &settings);
            #[cfg(windows)]
            let files = Files::for_start(&updates, card.as_ref(), &settings.sources);
            #[cfg(target_os = "linux")]
            let official = files.ok().map(|files| {
                let there = fetch::is_complete(&data_folder, &files.larp);
                (files.larp.version, there)
            });
            #[cfg(windows)]
            let official = files.ok().and_then(|files| {
                files.larp.map(|larp| {
                    let there = fetch::is_complete(&data_folder, &larp);
                    (larp.version, there)
                })
            });
            let link_key = link.as_ref().map(|build| Source::of(build).key());
            let link = link.map(|build| {
                let installed = builds::installed(&data_folder, &build);
                (build.repository, installed)
            });
            let mut known: Vec<_> = offered
                .iter()
                .map(|build| Source::of(build).key())
                .collect();
            if let Some(key) = link_key {
                known.push(key);
            }
            let leftovers = builds::unlisted(&data_folder, &known);
            deliver(
                &sender,
                Message::BuildsSeen(
                    look,
                    Seen {
                        target: data_folder,
                        installed,
                        official,
                        link,
                        leftovers,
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

    /// The installed builds whose makers offered nothing newer when they were last asked.
    pub(super) fn current_builds(&self) -> Vec<BuildRef> {
        self.offered_builds()
            .iter()
            .filter(|build| {
                let source = Source::of(build);
                let installed = self.installed_build(build);
                installed.is_some_and(|installed| !installed.damaged)
                    && !self.shelf.problems.contains_key(&build.id)
                    && self
                        .shelf
                        .newest
                        .get(&build.id)
                        .is_some_and(|(stored, release)| {
                            *stored == source && builds::offer(release, installed).is_none()
                        })
            })
            .map(|build| BuildRef::Id(build.id.clone()))
            .collect()
    }

    pub(super) fn installed_build(&self, build: &Build) -> Option<&Installed> {
        let source = Source::of(build);
        let seen = self.shelf.seen.as_ref()?;
        if Some(&seen.target) != self.data_folder().as_ref() {
            return None;
        }
        if let Some(installed) = seen.installed.get(&build.id)
            && installed.source == source.key()
            && self.more.warned_sources.get(&build.id) == Some(&source)
        {
            return Some(installed);
        }
        if let Some((repository, Some(installed))) = &seen.link
            && *repository == build.repository
            && installed.source == source.key()
            && builds::larp_confirmed(&self.more, build)
        {
            return Some(installed);
        }
        seen.leftovers
            .iter()
            .find(|leftover| {
                leftover.build.repository == build.repository
                    && leftover.installed.source == source.key()
                    && card_key(&leftover.build) == card_key(build)
            })
            .map(|leftover| &leftover.installed)
    }

    /// The larp a leftover card names, by its card id.
    fn leftover_build(&self, id: &str) -> Option<Build> {
        let seen = self.shelf.seen.as_ref()?;
        if Some(&seen.target) != self.data_folder().as_ref() {
            return None;
        }
        seen.leftovers
            .iter()
            .find(|leftover| card_key(&leftover.build) == id)
            .map(|leftover| leftover.build.clone())
    }

    /// The chosen build's installation as the data folder holds it, when the list in use no
    /// longer names the build.
    fn installed_unlisted(&self, id: &str) -> Option<&builds::Unlisted> {
        let seen = self.shelf.seen.as_ref()?;
        if Some(&seen.target) != self.data_folder().as_ref() {
            return None;
        }
        seen.leftovers
            .iter()
            .find(|leftover| leftover.build.id == id)
    }

    /// The name the chosen build is shown by when the list no longer names it: the name it was
    /// installed under, else the name its last run recorded, else its id.
    fn installed_name(&self, id: &str, recorded: &str) -> String {
        if recorded != id && !recorded.is_empty() {
            return recorded.to_owned();
        }
        self.history
            .as_ref()
            .and_then(|record| {
                record
                    .runs()
                    .iter()
                    .rev()
                    .find(|run| run.build.id.as_deref() == Some(id))
                    .map(|run| run.build.name.clone())
            })
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| id.to_owned())
    }

    /// The sentence beside Play when a start could not be made, naming a chosen build the list
    /// has dropped by the name it was installed under.
    pub(super) fn start_sentence(
        &self,
        error: &builds::StartError,
        maker: Option<Maker>,
    ) -> String {
        if let builds::StartError::Files(setup::FilesError::BuildNotInstalled { id, name: None }) =
            error
        {
            let name = self.installed_name(id, id);
            if name != *id {
                return words::build_no_longer_offered(&name);
            }
        }
        words::start_files_error(error, maker)
    }

    /// The repository of the larp whose save set is `larp-<32 hex>`, from the link in the settings
    /// or an installation under the data folder; `None` when neither names it.
    pub(super) fn saves_repository(&self, id: &str) -> Option<String> {
        let hash = id.strip_prefix("larp-")?;
        let matches = |build: &Build| Source::of(build).key().to_string().starts_with(hash);
        if let Some(build) = self.link_build()
            && matches(&build)
        {
            return Some(build.repository);
        }
        #[cfg(target_os = "linux")]
        {
            let data = self.data_folder()?;
            let mut known: Vec<_> = self
                .offered_builds()
                .iter()
                .map(|build| Source::of(build).key())
                .collect();
            if let Some(build) = self.link_build() {
                known.push(Source::of(&build).key());
            }
            builds::unlisted(&data, &known)
                .into_iter()
                .find(|leftover| matches(&leftover.build))
                .map(|leftover| leftover.build.repository)
        }
        #[cfg(not(target_os = "linux"))]
        {
            None
        }
    }

    /// The installed version of the link's larp, as the last look found it, and whether its files
    /// are missing or changed.
    pub(super) fn link_installed_version(&self, repository: &str) -> Option<(String, bool)> {
        let seen = self.shelf.seen.as_ref()?;
        if Some(&seen.target) != self.data_folder().as_ref() {
            return None;
        }
        let (repo, installed) = seen.link.as_ref()?;
        if repo != repository {
            return None;
        }
        installed
            .as_ref()
            .map(|installed| (installed.version.clone(), installed.damaged))
    }

    /// What the link's larp or a leftover card of this repository failed at, under its card and
    /// on the offer of the link's larp.
    pub(super) fn link_problem(&self, repository: &str) -> Option<String> {
        let build = builds::larp_build(repository).ok()?;
        let source = Source::of(&build);
        let target = self.data_folder()?;
        self.shelf
            .problems
            .get(&card_key(&build))
            .filter(|problem| problem.source == source && problem.target == Some(target))
            .map(|problem| problem.sentence.clone())
    }

    /// Notes why the link's larp cannot be installed or removed now, beside its card.
    pub(super) fn link_refuse(&mut self, build: &Build, sentence: String) {
        self.shelf.problems.insert(
            card_key(build),
            Problem {
                source: Source::of(build),
                target: self.data_folder(),
                sentence,
            },
        );
    }

    /// What the install or removal of the link's larp is doing, while it runs for this build.
    pub(super) fn link_shown_work(&self, build: &Build) -> Option<BuildWork> {
        let work = self.shelf.work.as_ref()?;
        (Source::of(&work.build) == Source::of(build) && work.consent.target == self.data_folder())
            .then(|| work.shown())
    }

    /// Whether an install or removal of a repository larp for `repository` is under way.
    pub(super) fn link_work_in_progress(&self, repository: &str) -> bool {
        self.shelf.work.as_ref().is_some_and(|work| {
            builds::is_repository_larp_build(&work.build) && work.build.repository == repository
        })
    }

    /// Forgets why the link's larp failed before, when the link comes or goes.
    pub(super) fn link_forget(&mut self, repository: &str) {
        if let Ok(build) = builds::larp_build(repository) {
            self.shelf.problems.remove(&card_key(&build));
        }
    }

    /// Whether any install or removal of a build is under way.
    pub(super) fn any_build_work(&self) -> bool {
        self.shelf.work.is_some()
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
        let key = card_key(build);
        let now = self.consent_now(build);
        if let Some((token, stored, shown)) = self.shelf.consents.get(&key)
            && *stored == now
            && shown.as_ref() == self.installed_build(build)
        {
            return token.to_string();
        }
        self.shelf.consent_next = self.shelf.consent_next.wrapping_add(1);
        let token = self.shelf.consent_next;
        let shown = self.installed_build(build).cloned();
        self.shelf.consents.insert(key, (token, now, shown));
        token.to_string()
    }

    /// The build entry a consent was shown for, while it is still the build, its source and its
    /// install target that consent names.
    fn consented(&self, build: &BuildRef, consent: &str) -> Option<Build> {
        let entry = match build {
            BuildRef::Official => self.link_build()?,
            BuildRef::Id(id) => self.offered(id).or_else(|| self.leftover_build(id))?,
        };
        let key = card_key(&entry);
        let (token, stored, shown) = self.shelf.consents.get(&key)?;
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
        self.source_matches(&card_key(build), &source) && self.consent_now(build) == *consent
    }

    /// Makes `build` the build Play starts, where it can start: larp's official release, which
    /// Play brings itself, or an installed build the list in use still names. The build sheet
    /// closes once the choice is good.
    pub(super) fn choose_build(&mut self, build: BuildRef) {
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
            self.forget_kept_play();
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
        #[cfg(any(target_os = "linux", windows))]
        if self.storage_stage().is_some() {
            return Some(words::BUILDS_WHILE_CLEARING.to_owned());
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
                    card_key(build),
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
        if builds::is_repository_larp_build(&entry) {
            self.install_linked_larp(entry, warned);
            return;
        }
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

    /// Installs or updates the larp of the repository link in use, from the update its last look
    /// offered. A link whose warning the person has not answered with install yet is installed
    /// only with `warned`, which confirms the link then.
    fn install_linked_larp(&mut self, entry: Build, warned: bool) {
        if self.builds_unavailable().is_some() || self.shelf.work.is_some() {
            return;
        }
        let confirmed = builds::larp_confirmed(&self.more, &entry);
        if !warned && !confirmed {
            return;
        }
        let Some(update) = self.source_offer_update_cloned() else {
            // The repository has not answered yet: the warning's answer is kept, and the
            // download starts once its look offers a release.
            if !confirmed && warned {
                self.source_confirm(&entry);
            }
            self.source_install_pending();
            return;
        };
        let id = card_key(&entry);
        self.bump_stamp(&id);
        let Some(data) = self.judged_for(&entry) else {
            return;
        };
        if !confirmed && warned {
            self.source_confirm(&entry);
        }
        self.source_install_cleared();
        self.shelf.problems.remove(&id);
        let entry_id = entry.repository.clone();
        if !self.begin_link_install(entry, data, update) {
            self.link_refuse_repository(&entry_id, words::BUILD_BUSY.to_owned());
        }
    }

    /// Starts installing the release `update` as the link's larp, from its repository's newest
    /// release, beside whatever version is installed. Returns whether the work began.
    pub(super) fn begin_link_install(
        &mut self,
        build: Build,
        data: DataFolder,
        update: builds::Update,
    ) -> bool {
        if self.shelf.work.is_some() {
            return false;
        }
        let id = card_key(&build);
        let number = self.next_build_number();
        let cancel = Cancel::default();
        self.shelf.problems.remove(&id);
        let work = Work {
            number,
            consent: self.consent_now(&build),
            build: build.clone(),
            data: data.clone(),
            removing: false,
            cancel: cancel.clone(),
            progress: None,
        };
        let sender = self.sender.clone();
        #[cfg(test)]
        let door = self.source_door.clone();
        self.begin_build_work(work, move || {
            let tell = |worked| deliver(&sender, Message::BuildWorked(number, worked));
            #[cfg(test)]
            let installed = match &door {
                Some(door) => builds::install_update_with(
                    &door.conduct,
                    data.path(),
                    &build,
                    &update,
                    &cancel,
                    &mut |progress| {
                        tell(Worked::Progress(progress));
                    },
                ),
                None => builds::install_update(&data, &build, &update, &cancel, &mut |progress| {
                    tell(Worked::Progress(progress));
                }),
            };
            #[cfg(not(test))]
            let installed =
                builds::install_update(&data, &build, &update, &cancel, &mut |progress| {
                    tell(Worked::Progress(progress));
                });
            drop(data);
            tell(Worked::Installed(installed));
        });
        if self.shelf.work.is_some() {
            // A look at the same link's repository ends without a trace; the install's end asks
            // the repository anew.
            self.end_source_look(true);
        }
        true
    }

    /// Notes why the link's larp cannot be installed now, beside its card.
    fn link_refuse_repository(&mut self, repository: &str, sentence: String) {
        if let Ok(build) = builds::larp_build(repository) {
            self.link_refuse(&build, sentence);
        }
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
        let id = card_key(&entry);
        let Some(expected) = self.installed_build(&entry).cloned() else {
            return;
        };
        self.bump_stamp(&id);
        let Some(data) = self.judged_for(&entry) else {
            return;
        };
        self.shelf.problems.remove(&id);
        let linked = builds::is_repository_larp_build(&entry);
        let current = self.larp_source_repository().as_deref() == Some(entry.repository.as_str());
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
        if linked && current && self.shelf.work.is_some() {
            // A look at the link's own repository ends without a trace; the removal's end asks
            // anew. Another link's leftover leaves the look in use alone.
            self.end_source_look(true);
        }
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
                    card_key(&work.build),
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
        let target = consent.target.clone();
        let work_data = work.data.clone();
        let (id, source) = (card_key(&build), Source::of(&build));
        let linked = builds::is_repository_larp_build(&build);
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
                        if linked {
                            self.source_installed(&build.repository, target.as_deref());
                        }
                        if current {
                            self.shelf.problems.remove(&id);
                            if let Some(seen) = &mut self.shelf.seen
                                && !linked
                            {
                                seen.installed.insert(id, installed);
                            }
                            self.files_looked_for();
                            // The system check judged the space and the larp of the first Play
                            // while the link's larp was missing; it asks again now it is there.
                            if linked {
                                self.start_check();
                            }
                        }
                    }
                    // The version before stays, and the card says what it said before.
                    Err(InstallError::Cancelled) => {
                        if linked {
                            self.source_install_ended(&build.repository, target.as_deref());
                        }
                        if current && linked {
                            let previous = builds::installed(work_data.path(), &build).map_or(
                                words::PreviousLarp::Absent,
                                |installed| {
                                    if installed.damaged {
                                        words::PreviousLarp::Damaged
                                    } else {
                                        words::PreviousLarp::Whole
                                    }
                                },
                            );
                            let sentence = words::larp_download_cancelled(
                                &words::larp_build_label(&build.repository),
                                previous,
                            );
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
                    Err(error) => {
                        self.log("the install of a build", &error);
                        if linked {
                            self.source_install_ended(&build.repository, target.as_deref());
                        }
                        if current {
                            let sentence =
                                words::install_error(&error, &self.shown_build_name(&build));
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
                        if linked {
                            self.source_after_removal(&build.repository, target.as_deref());
                        }
                        if current {
                            self.shelf.problems.remove(&id);
                            if let Some(seen) = &mut self.shelf.seen
                                && !linked
                            {
                                seen.installed.remove(&id);
                            }
                        }
                    }
                    Err(error) => {
                        self.log("the removal of a build", &error);
                        if linked {
                            self.source_install_ended(&build.repository, target.as_deref());
                        }
                        if current {
                            let sentence =
                                words::remove_error(&error, &self.shown_build_name(&build));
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
        let link = self.link_build();
        let official = self
            .shelf
            .seen
            .as_ref()
            .and_then(|seen| seen.official.clone());
        let leftovers: Vec<builds::Unlisted> = self
            .shelf
            .seen
            .as_ref()
            .filter(|seen| Some(&seen.target) == target.as_ref())
            .map_or_else(Vec::new, |seen| seen.leftovers.clone());
        let leftovers: Vec<builds::Unlisted> = leftovers
            .into_iter()
            .filter(|leftover| {
                !offered
                    .iter()
                    .any(|build| card_key(build) == card_key(&leftover.build))
            })
            .filter(|leftover| builds::is_repository_larp_build(&leftover.build))
            .collect();
        let link_installed = link
            .as_ref()
            .and_then(|build| self.installed_build(build))
            .map(|installed| installed.version.clone());
        let link_offer = link
            .as_ref()
            .and_then(|build| self.source_card_offer(build));
        let link_ask_first = link
            .as_ref()
            .is_none_or(|build| !builds::larp_confirmed(&self.more, build));
        let link_work = link.as_ref().and_then(|build| self.link_shown_work(build));
        let link_problem = link.as_ref().and_then(|build| {
            let source = Source::of(build);
            self.shelf
                .problems
                .get(&card_key(build))
                .filter(|problem| problem.source == source && problem.target == target)
                .map(|problem| problem.sentence.clone())
                .or_else(|| self.source_look_problem(&build.repository))
                .or_else(|| self.source_refusal_problem())
        });
        let mut consents = vec![
            link.as_ref()
                .map_or_else(String::new, |build| self.card_consent(build)),
        ];
        for build in &offered {
            consents.push(self.card_consent(build));
        }
        for leftover in &leftovers {
            consents.push(self.card_consent(&leftover.build));
        }
        let mut cards = vec![match &link {
            Some(build) => BuildCard {
                id: BuildRef::Official,
                name: words::larp_card_name(&build.repository),
                line: String::new(),
                source: BuildSource::Link,
                version: link_installed.clone(),
                installed: link_installed.is_some(),
                offer: link_offer,
                ask_first: link_ask_first,
                work: link_work,
                problem: link_problem,
            },
            None => BuildCard::official(
                official.as_ref().map(|(version, _)| version.clone()),
                official.is_some_and(|(_, there)| there),
            ),
        }];
        let mut ids = vec![None];
        let mut work_shown = cards.first().is_some_and(|card| {
            matches!(
                card.work,
                Some(BuildWork::Starting | BuildWork::Installing(_) | BuildWork::Removing)
            )
        });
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
                    repair: installed.is_some_and(|installed| installed.damaged),
                    changed: false,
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
        // A larp a removed link left behind: listed as any installed build is, removable, and not
        // a choice for Play.
        for leftover in &leftovers {
            let key = card_key(&leftover.build);
            let source = Source::of(&leftover.build);
            let installed = self.installed_build(&leftover.build);
            let installed = installed.is_some();
            let version = Some(leftover.installed.version.clone());
            let problem = self
                .shelf
                .problems
                .get(&key)
                .filter(|problem| problem.source == source && problem.target == target)
                .map(|problem| problem.sentence.clone());
            cards.push(BuildCard {
                id: BuildRef::Id(key.clone()),
                name: words::larp_card_name(&leftover.build.repository),
                line: String::new(),
                source: BuildSource::Unlisted,
                version,
                installed,
                offer: None,
                ask_first: false,
                work: None,
                problem,
            });
            ids.push(Some(key));
        }
        // A chosen build that this computer is not offered still shows as the one Play starts, so
        // that Play is never taken to start another. A build the list no longer names keeps the
        // name it was installed under and shows its installation.
        let chosen = self.more.build.clone();
        if let Some(id) = &chosen
            && !ids.iter().flatten().any(|known| known == id)
        {
            let (listed, problem) = self.unoffered_build(id);
            let installed = if listed.is_none() {
                self.installed_unlisted(id).cloned()
            } else {
                None
            };
            let (name, line) = match (&listed, &installed) {
                (Some(build), _) => (build.name.clone(), build.line.clone()),
                (None, Some(leftover)) => {
                    (self.installed_name(id, &leftover.build.name), String::new())
                }
                (None, None) => (self.installed_name(id, id), String::new()),
            };
            let (version, is_installed, consent) = match &installed {
                Some(leftover) => (
                    Some(leftover.installed.version.clone()),
                    true,
                    self.card_consent(&leftover.build),
                ),
                None => (None, false, String::new()),
            };
            cards.push(BuildCard {
                id: BuildRef::Id(id.clone()),
                name,
                line,
                source: BuildSource::Unlisted,
                version,
                installed: is_installed,
                offer: None,
                ask_first: false,
                work: None,
                problem,
            });
            ids.push(Some(id.clone()));
            consents.push(consent);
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
            checking: self.shelf.check.is_some() || self.source_look_running(),
            busy,
            hidden_work,
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "../../../tests/unit/launcher/builds.rs"]
mod tests;
