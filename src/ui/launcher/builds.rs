//! The builds Play can start, on Play's cards, its build sheet and the Builds page: larp's official
//! release, the builds from their makers' releases that the signed list offers this computer, the
//! ones shown gray with the reason they are not for it, the own builds the person added by their
//! repository links, and the signed list's "Soon" entries. Their installs, updates, removals and
//! look-ups run beside the window, one install or removal at a time and none of them while a job
//! of Play's or a game started elsewhere runs; Play waits for an install or removal under way.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;

use crate::engine::builds::{
    self, ChoiceError, FileRule, InstallError, Installed, LookupError, OwnBuild, OwnChoice,
    OwnInstall, OwnLookup, Release, Source, own,
};
use crate::engine::fetch::{self, Cancel};
use crate::engine::hardware::Maker;
use crate::engine::list::{self, Build, CardMaker, Dropped, Lists, Reason};
use crate::engine::setup::{self, Files};
use crate::engine::state::DataFolder;
use crate::engine::update::Updates;
use crate::ui::screen::{
    AddBuild, BuildCard, BuildOffer, BuildQuestion, BuildRef, BuildSource, BuildWork, Builds,
    FileChoice, FileRow, OwnCard, Stage,
};
use crate::ui::words;

use super::{Cause, Kind, Message, Unopened, Worker, deliver, progress_shown};

/// What a card showed an install or removal was asked for: the build's source, the data folder
/// its files go into and whether it fit here, so a question about a card whose build stops or
/// starts to fit changes nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Consent {
    source: Source,
    target: Option<PathBuf>,
    fits: bool,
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
    /// The last look-up of each own build, by its id: the release's rows and the archive the rule
    /// took.
    own_looks: BTreeMap<String, (Source, OwnLookup)>,
    /// The archive an own build's card offers, by its id, with the mark the API gave it.
    own_newest: BTreeMap<String, (Source, OwnChoice)>,
    /// The own builds whose OTHER FILE button showed the file rows again.
    file_open: BTreeSet<String>,
    /// Why the last look-up, install or removal of a build failed, by its id.
    problems: BTreeMap<String, Problem>,
    /// The sentence of each build's last failed look-up, by its id.
    unanswered: BTreeMap<String, String>,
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
    /// The ADD BUILD box: open or not, the link in it, why it is refused, and the question it
    /// asks before any host is asked.
    add_open: bool,
    add_link: String,
    add_refused: String,
    add_question: Option<BuildQuestion>,
    /// Counts the asks to show a card an entered link is already of, and which card it is.
    reveal: u64,
    reveal_target: Option<BuildRef>,
    /// The card maker each own build was last asked for on its own, by id: a card first seen
    /// asks once with the maker known then, and asks again when the maker becomes known or
    /// changes, or after the card was removed and added again.
    own_asked: BTreeMap<String, Option<CardMaker>>,
    /// Counts the presses of Play that wait for the person's yes to a broken version.
    broken_asked: u64,
    /// The serial of the last list whose faults in `dropped` were logged.
    faults_logged: Option<u64>,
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
    /// The programs of each own build whose unpacked version waits for its program pick, by id.
    own_pending: BTreeMap<String, Vec<String>>,
    /// Whether each own build's folder holds anything downloaded, by id.
    own_files: BTreeMap<String, bool>,
    /// Installations no list or setting names any more, such as a build a removed own card left:
    /// each keeps the name it was installed under and is removable as any build is.
    leftovers: Vec<builds::Unlisted>,
}

/// The key a build's card, consent, problem and work answer under: its id, or the source of a
/// record a removed own build left, which is never a build of the signed list.
fn card_key(build: &Build) -> String {
    if own::is_own_id(&build.id) {
        build.id.clone()
    } else if builds::is_repository_larp_build(build) {
        format!("source:{}", build.repository)
    } else {
        build.id.clone()
    }
}

/// Whether the list in use by now drops `version` of `build`.
fn is_dropped(updates: Option<&Updates>, build: &Build, version: &str) -> bool {
    updates.is_some_and(|updates| {
        let dropped = |lists: &Lists| builds::dropped(lists.current(), build, Some(version));
        updates.with_lists(dropped).is_some()
    })
}

/// Puts on `card` what the list says against its build: REMOVE alone is left on one that is
/// blocked or not installed, any other goes on as it is. A blocked one gets nothing of its maker:
/// a failed look-up, which `unanswered` holds, is not named on it.
fn show_dropped(card: &mut BuildCard, entry: Dropped, unanswered: &BTreeMap<String, String>) {
    let blocked = entry.reason == Reason::Malware;
    if blocked
        && matches!(&card.id, BuildRef::Id(id) if unanswered.get(id) == card.problem.as_ref())
    {
        card.problem = None;
    }
    card.gray = blocked || !card.installed;
    card.reason.clear();
    card.sentence.clear();
    card.ask_first = false;
    if card.gray {
        card.offer = None;
        let said = if blocked {
            words::blocked(&entry.text)
        } else {
            entry.text
        };
        card.problem = Some(words::with_problem(said, card.problem.take()));
    } else {
        card.reason = entry.text;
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
    /// What look-up of an own build found, or why it found nothing.
    OwnFound(Box<OwnLookup>),
    OwnLookupFailed(Box<LookupError>),
    Progress(fetch::Progress),
    Installed(Result<Installed, InstallError>),
    Removed(Result<(), InstallError>),
    /// What installing an own build did: installed, or waiting for its program pick.
    OwnInstalled(Box<Result<OwnInstall, InstallError>>),
}

impl Worker {
    // A failed query can keep the official package but cannot authorize a restricted build.
    pub(super) fn current_build_card(&self) -> Option<&crate::engine::hardware::Card> {
        self.report.as_ref()?.card.as_ref()
    }

    /// Every build the signed list in use names, in its order.
    fn listed_builds(&self) -> Vec<Build> {
        let Some(updates) = &self.updates else {
            return Vec::new();
        };
        updates.with_lists(|lists| lists.current().builds.clone())
    }

    /// How a build the list names stands here. Own builds fit every computer they exist on.
    /// Before the first system check has ended, a build with `makers` is not decided by the card
    /// alone: `None` stands for a card shown only while it is chosen.
    fn standing_of(&self, build: &Build) -> Option<builds::Standing> {
        if own::is_own_id(&build.id) {
            return Some(builds::Standing::Fits);
        }
        if self.report.is_none()
            && build.systems.contains(&builds::THIS_SYSTEM)
            && !build.makers.is_empty()
        {
            return None;
        }
        Some(if self.report.is_some() {
            builds::standing(build, self.current_build_card(), &self.more)
        } else {
            builds::standing_until_check(build, &self.more)
        })
    }

    /// What the list in use says against `build` at `version`.
    fn dropped(&self, build: &Build, version: Option<&str>) -> Option<Dropped> {
        let updates = self.updates.as_ref()?;
        updates.with_lists(|lists| builds::dropped(lists.current(), build, version))
    }

    /// Whether the list offers the build for this computer.
    fn fits(&self, build: &Build) -> bool {
        self.standing_of(build)
            .is_some_and(|standing| standing.fits())
    }

    /// The build the list in use names by `id`, whatever its standing here.
    fn listed(&self, id: &str) -> Option<Build> {
        self.listed_builds()
            .into_iter()
            .find(|build| build.id == id)
    }

    /// The own-build entry the settings read, by its id.
    pub(super) fn own_entry(&self, id: &str) -> Option<OwnBuild> {
        self.more.own_builds.find_id(id).cloned()
    }

    /// The own build `id` gives, when its entry is read.
    pub(super) fn own_build_of(&self, id: &str) -> Option<Build> {
        self.own_entry(id)?.build()
    }

    /// The own build `id` named in one line: `<name> (<host>/<owner>)`, or its id while no entry
    /// names it.
    pub(super) fn own_label(&self, id: &str) -> String {
        self.more
            .own_builds
            .repository_for_id(id)
            .map_or_else(|| id.to_owned(), |repository| own::label_of(&repository))
    }

    /// Whether the list in use or the settings still name the entry `source` was taken from.
    fn source_matches(&self, id: &str, source: &Source) -> bool {
        if own::is_own_id(id) {
            return self
                .own_build_of(id)
                .is_some_and(|build| Source::of(&build) == *source);
        }
        if let Some(build) = self.leftover_build(id)
            && Source::of(&build) == *source
        {
            return true;
        }
        self.listed(id)
            .is_some_and(|build| Source::of(&build) == *source)
    }

    /// The name the signed list gives the build of this id, or the one it was installed under
    /// where the list names it no more.
    pub(super) fn build_name(&self, id: &str) -> String {
        if own::is_own_id(id) {
            return self.own_label(id);
        }
        self.listed(id)
            .map_or_else(|| self.installed_name(id), |build| build.name)
    }

    /// The name a build is shown by on the Getting ready list and the run: an own build by its
    /// one-line form, every other by its list name.
    pub(super) fn larp_build_name(
        &self,
        installed: &Installed,
        data_folder: &std::path::Path,
    ) -> String {
        if builds::is_repository_larp(installed) {
            if let Some(entry) = self.more.own_builds.find_id(&installed.id) {
                return entry.label();
            }
            #[cfg(target_os = "linux")]
            return builds::repository_of(data_folder, installed).map_or_else(
                || words::LARP_YOUR_REPOSITORY.to_owned(),
                |repository| own::label_of(&repository),
            );
            #[cfg(not(target_os = "linux"))]
            let _ = data_folder;
        }
        self.build_name(&installed.id)
    }

    /// The name a build's own failure sentences call it by: an own build its one-line form, every
    /// other its list name.
    fn shown_build_name(&self, build: &Build) -> String {
        if builds::is_repository_larp_build(build) {
            own::label_of(&build.repository)
        } else {
            self.build_name(&build.id)
        }
    }

    pub(super) fn build_target_changed(&mut self) {
        self.stop_build_check();
        self.shelf.seen = None;
        self.shelf.consents.clear();
        self.shelf.newest.clear();
        self.shelf.own_looks.clear();
        self.shelf.own_newest.clear();
        self.shelf.file_open.clear();
        self.shelf.problems.clear();
    }

    /// Looks beside the window at what the data folder holds of the builds.
    pub(super) fn look_at_builds(&mut self) {
        let (Some(data_folder), Some(updates)) = (self.data_folder(), self.updates.clone()) else {
            return;
        };
        self.log_dropped_faults(&updates);
        let listed = self.listed_builds();
        let own_entries: Vec<OwnBuild> = self.more.own_builds.iter().cloned().collect();
        self.shelf.looks = self.shelf.looks.wrapping_add(1);
        let (look, sender) = (self.shelf.looks, self.sender.clone());
        let card = self.known_card.clone();
        let settings = self.more.clone();
        self.spawn("builds", move || {
            let mut installed = BTreeMap::new();
            for build in &listed {
                if let Some(found) = builds::installed(&data_folder, build) {
                    installed.insert(build.id.clone(), found);
                }
            }
            let mut own_pending = BTreeMap::new();
            let mut own_files = BTreeMap::new();
            let mut known: Vec<_> = listed.iter().map(|build| Source::of(build).key()).collect();
            for entry in &own_entries {
                let Some(build) = entry.build() else {
                    continue;
                };
                known.push(Source::of(&build).key());
                if let Some(found) = builds::installed(&data_folder, &build) {
                    installed.insert(build.id.clone(), found);
                }
                if let Some(programs) = builds::pending_programs(&data_folder, &build) {
                    own_pending.insert(build.id.clone(), programs);
                }
                own_files.insert(
                    build.id.clone(),
                    builds::download_started(&data_folder, &build),
                );
            }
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
            let mut leftovers = builds::unlisted(&data_folder, &known);
            // Of several sources of one build, its card shows the one that `builds::chosen` starts.
            leftovers.sort_by_key(|left| {
                settings.warned_sources.get(&left.build.id) != Some(&Source::of(&left.build))
            });
            deliver(
                &sender,
                Message::BuildsSeen(
                    look,
                    Seen {
                        target: data_folder,
                        installed,
                        official,
                        own_pending,
                        own_files,
                        leftovers,
                    },
                ),
            );
        });
    }

    /// Logs, once for each list, what of its `dropped` cannot be read.
    fn log_dropped_faults(&mut self, updates: &Updates) {
        let (serial, faults) = updates.with_lists(|lists| {
            let list = lists.current();
            let left_out = list.left_out.iter();
            let faults = left_out.filter(|fault| fault.part.starts_with("dropped"));
            let faults: Vec<String> = faults.map(ToString::to_string).collect();
            (list.serial, faults)
        });
        if self.shelf.faults_logged.replace(serial) != Some(serial) {
            for fault in faults {
                self.log("the signed list", &fault);
            }
        }
    }

    pub(super) fn builds_seen(&mut self, look: u64, seen: Seen) {
        if look == self.shelf.looks && Some(&seen.target) == self.data_folder().as_ref() {
            // The record on the disk names the program: a kill before the settings kept it, or a
            // link added again to files that lie there, leaves the entry without it. A version
            // that waits for its program pick keeps the entry's own program.
            let programs: Vec<(String, String, bool)> = seen
                .installed
                .iter()
                .filter(|(id, _)| own::is_own_id(id))
                .map(|(id, installed)| {
                    (
                        id.clone(),
                        path_text(&installed.executable),
                        seen.own_pending.contains_key(id),
                    )
                })
                .collect();
            if self.state.is_some() {
                let mut changed = false;
                for (id, program, waiting) in programs {
                    if waiting
                        && self
                            .more
                            .own_builds
                            .find_id(&id)
                            .is_some_and(|entry| entry.program.is_some())
                    {
                        continue;
                    }
                    changed |= self.more.own_builds.set_program(&id, &program);
                }
                if changed {
                    self.touched = true;
                    self.save();
                }
            }
            self.shelf.seen = Some(seen);
            self.files_looked_for();
        }
    }

    /// Whether the update check asks the maker of `build`: when the list offers it for this
    /// computer, or the person tried it and it is installed; every read own build, installed or
    /// not. Nobody agreed to anything of a gray build's maker, and a build the list drops whole
    /// gets no updates.
    fn asks_maker(&self, build: &Build) -> bool {
        if self.dropped(build, None).is_some() {
            return false;
        }
        if own::is_own_id(&build.id) {
            return true;
        }
        match self.standing_of(build) {
            Some(builds::Standing::Fits) => true,
            Some(builds::Standing::Tried(_)) => self.installed_build(build).is_some(),
            _ => false,
        }
    }

    /// The installed builds whose makers offered nothing newer when they were last asked.
    pub(super) fn current_builds(&self) -> Vec<BuildRef> {
        let mut current: Vec<BuildRef> = self
            .listed_builds()
            .iter()
            .filter(|build| self.asks_maker(build))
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
            .collect();
        let Some(data_folder) = self.data_folder() else {
            return current;
        };
        for entry in self.more.own_builds.iter() {
            let Some(build) = entry.build() else {
                continue;
            };
            let source = Source::of(&build);
            let installed = self.installed_build(&build);
            let offered_nothing = installed.is_some_and(|installed| !installed.damaged)
                && !self.shelf.problems.contains_key(&build.id)
                && self
                    .shelf
                    .own_newest
                    .get(&build.id)
                    .is_some_and(|(stored, choice)| {
                        *stored == source
                            && builds::own_offer(&data_folder, &build, choice, installed).is_none()
                    });
            if offered_nothing {
                current.push(BuildRef::Id(build.id));
            }
        }
        current
    }

    pub(super) fn installed_build(&self, build: &Build) -> Option<&Installed> {
        let source = Source::of(build);
        let seen = self.shelf.seen.as_ref()?;
        if Some(&seen.target) != self.data_folder().as_ref() {
            return None;
        }
        if let Some(installed) = seen.installed.get(&build.id)
            && installed.source == source.key()
            && (own::is_own_id(&build.id)
                || self.more.warned_sources.get(&build.id) == Some(&source))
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
    fn installed_name(&self, id: &str) -> String {
        let installed = self
            .installed_unlisted(id)
            .map(|leftover| &*leftover.build.name);
        let last_run = || {
            let mut runs = self.history.as_ref()?.runs().iter().rev();
            runs.find(|run| run.build.id.as_deref() == Some(id))
                .map(|run| &*run.build.name)
        };
        // A record without a name has the id in its place.
        installed
            .filter(|name| *name != id && !name.is_empty())
            .or_else(last_run)
            .filter(|name| !name.is_empty())
            .unwrap_or(id)
            .to_owned()
    }

    /// The sentence beside Play when a start could not be made, naming a chosen build the list
    /// no longer names by the name it was installed under.
    /// For one the list drops, which nothing can install or repair, the list's text stands there.
    pub(super) fn start_sentence(
        &self,
        error: &builds::StartError,
        maker: Option<Maker>,
    ) -> String {
        if let builds::StartError::Files(
            setup::FilesError::BuildNotInstalled { .. } | setup::FilesError::BuildIncomplete { .. },
        ) = error
            && let Some(id) = &self.more.build
            && let Some(Dropped { text, .. }) = self.entry_against(id)
        {
            let name = self.build_name(id);
            return words::files_error(&setup::FilesError::BuildBroken { name, text }, maker);
        }
        if let builds::StartError::Files(setup::FilesError::BuildNotInstalled { id, name: None }) =
            error
        {
            if own::is_own_id(id) {
                return words::start_files_error(error, maker);
            }
            return words::build_no_longer_offered(&self.installed_name(id));
        }
        if let builds::StartError::Files(setup::FilesError::BuildBlocked { text, .. }) = error
            && let Some(id) = &self.more.build
        {
            return words::build_blocked(&self.build_name(id), text);
        }
        words::start_files_error(error, maker)
    }

    /// The list's entry against the version of `id` installed here, else against its newest one.
    fn entry_against(&self, id: &str) -> Option<Dropped> {
        let named = self.listed(id).or_else(|| self.own_build_of(id));
        let build = named.or_else(|| self.leftover_build(id));
        let installed = build.as_ref().and_then(|build| self.installed_build(build));
        let newest = self.shelf.newest.get(id);
        let newest = newest.map(|(_, release)| &*release.version);
        let version = installed.map(|installed| &*installed.version).or(newest);
        let link = build.as_ref().map(|build| &*build.repository);
        let updates = self.updates.as_ref()?;
        updates.with_lists(|lists| lists.current().dropped_build(id, link, version).cloned())
    }

    /// Why Play is off while the chosen build is one the list calls malware, by the check that
    /// refuses its start.
    pub(super) fn blocked_build(&self) -> Option<Stage> {
        let id = self.more.build.as_deref()?;
        let (updates, data_folder) = (self.updates.as_ref()?, self.data_folder()?);
        let card = self.current_build_card();
        let Err(ChoiceError::Blocked { text, .. }) =
            builds::chosen(updates, &data_folder, card, &self.more)
        else {
            return None;
        };
        Some(Stage::Blocked(words::build_blocked(
            &self.build_name(id),
            &text,
        )))
    }

    /// Counts a press of Play that was refused for want of the person's yes to a broken version:
    /// the question stands in the refusal's place.
    fn ask_about_broken(&mut self) {
        if !matches!(self.failed_on(), Some(Cause::Files)) {
            return;
        }
        let (Some(updates), Some(data_folder)) = (&self.updates, self.data_folder()) else {
            return;
        };
        if let Err(builds::StartError::Files(setup::FilesError::BuildBroken { .. })) =
            self.start_files(updates, &self.more, &data_folder)
        {
            self.after = None;
            self.shelf.broken_asked = self.shelf.broken_asked.wrapping_add(1);
        }
    }

    /// Keeps the person's yes to the installed version of `build`, which the list calls broken,
    /// and starts it; whether it was asked about that.
    fn play_broken(&mut self, build: &BuildRef, consent: &str) -> bool {
        let Some(entry) = self.consented(build, consent) else {
            return false;
        };
        let Some(installed) = self.installed_build(&entry) else {
            return false;
        };
        let version = installed.version.clone();
        let dropped = self.dropped(&entry, Some(&version));
        if dropped.is_none_or(|dropped| dropped.reason != Reason::Broken) {
            return false;
        }
        let versions = self.more.broken_builds.entry(entry.id).or_default();
        if versions.insert(version) {
            self.touched = true;
            self.save();
        }
        self.press_play();
        true
    }

    /// The repository of the own build whose save set is `larp-<32 hex>`, from the settings or an
    /// installation under the data folder; `None` when neither names it.
    pub(super) fn saves_repository(&self, id: &str) -> Option<String> {
        if !own::is_own_id(id) {
            return None;
        }
        if let Some(repository) = self.more.own_builds.repository_for_id(id) {
            return Some(repository);
        }
        #[cfg(target_os = "linux")]
        {
            let data = self.data_folder()?;
            let mut known: Vec<_> = self
                .listed_builds()
                .iter()
                .map(|build| Source::of(build).key())
                .collect();
            for entry in self.more.own_builds.iter() {
                if let Some(build) = entry.build() {
                    known.push(Source::of(&build).key());
                }
            }
            builds::unlisted(&data, &known)
                .into_iter()
                .find(|leftover| builds::repository_larp_id(leftover.installed.source) == id)
                .map(|leftover| leftover.build.repository)
        }
        #[cfg(not(target_os = "linux"))]
        {
            None
        }
    }

    /// What the own build `id` failed at, under its card: the last look-up, install or removal
    /// for this build and data folder.
    pub(super) fn own_problem(&self, id: &str, source: &Source) -> Option<String> {
        let target = self.data_folder()?;
        self.shelf
            .problems
            .get(id)
            .filter(|problem| problem.source == *source && problem.target == Some(target))
            .map(|problem| problem.sentence.clone())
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
            fits: self.fits(build),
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
            BuildRef::Official => return None,
            BuildRef::Id(id) => self
                .listed(id)
                .or_else(|| self.leftover_build(id))
                .or_else(|| self.own_build_of(id))?,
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
    /// A work holds its own copy of the build, so a new list never flips whether it fits; only
    /// another graphics card found while it runs does. Across that, what the work found or
    /// failed at still lands on its card: a failed one still says why there, gray or ordinary.
    fn work_current(&self, build: &Build, consent: &Consent) -> bool {
        let source = Source::of(build);
        consent.source == source
            && self.source_matches(&card_key(build), &source)
            && consent.target == self.data_folder()
    }

    /// Keeps the yes of an own build whose card answered the add question with ADD, before
    /// anything can fail. Returns whether it was already yes.
    fn own_confirmed_now(&mut self, id: &str) -> bool {
        if self.more.own_builds.confirm_id(id) {
            self.touched = true;
            self.save();
        }
        self.more
            .own_builds
            .find_id(id)
            .is_some_and(|entry| entry.confirmed)
    }

    /// Makes `build` the build Play starts, where it can start: larp's official release, which
    /// Play brings itself, or an installed build the list in use names for this computer, the
    /// person agreed to try, or the person added. The build sheet closes once the choice is good.
    pub(super) fn choose_build(&mut self, build: BuildRef) {
        let choice = match build {
            BuildRef::Official => None,
            BuildRef::Id(id) => {
                let entry = self
                    .listed(&id)
                    .or_else(|| self.own_build_of(&id))
                    .or_else(|| self.leftover_build(&id));
                let Some(entry) = entry.filter(|entry| card_key(entry) == entry.id) else {
                    return;
                };
                let Some(installed) = self.installed_build(&entry) else {
                    return;
                };
                let may_use = match self.dropped(&entry, Some(&installed.version)) {
                    Some(dropped) => dropped.reason != Reason::Malware,
                    None => self
                        .standing_of(&entry)
                        .is_some_and(|standing| standing.may_use()),
                };
                if !may_use {
                    return;
                }
                if own::is_own_id(&entry.id)
                    && !self
                        .more
                        .own_builds
                        .find_id(&entry.id)
                        .is_some_and(|entry| entry.confirmed)
                {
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

    /// The person answered the add question with ADD for the installed own build `build`: keeps
    /// its yes and chooses it.
    pub(super) fn confirm_own_build(&mut self, build: &BuildRef, consent: &str) {
        if self.state.is_none() {
            return;
        }
        let Some(entry) = self.consented(build, consent) else {
            return;
        };
        if !own::is_own_id(&entry.id) {
            return;
        }
        if !self.own_confirmed_now(&entry.id) {
            return;
        }
        self.bump_stamp(&entry.id);
        self.choose_build(BuildRef::Id(entry.id));
    }

    pub(super) fn open_build_sheet(&mut self) {
        self.shelf.sheet = true;
    }

    pub(super) fn close_build_sheet(&mut self) {
        self.shelf.sheet = false;
    }

    /// Why nothing can be installed, updated, removed or looked up now.
    pub(super) fn builds_unavailable(&self) -> Option<String> {
        #[cfg(any(target_os = "linux", windows))]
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
            Some(job) if job.kind == Kind::Winecfg && job.open => {
                Some(words::WINECFG_OPEN.to_owned())
            }
            #[cfg(target_os = "linux")]
            Some(job) if matches!(job.kind, Kind::Reset | Kind::Winecfg) => {
                Some(words::WINDOWS_FOLDER.to_owned())
            }
            Some(_) => Some(words::BUILDS_WHILE_SETTING_UP.to_owned()),
            None => None,
        }
    }

    /// Whether [`Self::builds_unavailable`] tells of settings or a data folder that cannot be
    /// opened. Those another launcher holds are only waited for.
    pub(super) fn builds_fault(&self) -> bool {
        self.state.is_none()
            && self.state_problem.is_some()
            && self.job.is_none()
            && self.external_game.is_none()
            && self.refused_at.is_none()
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

    /// The pace an own build's look-up of this launcher keeps: the test door's in tests, the
    /// released one otherwise.
    fn own_pace(&self) -> builds::Pace {
        #[cfg(test)]
        if let Some(door) = &self.source_door {
            return door.pace.clone();
        }
        builds::Pace::RELEASED
    }

    /// The conduct an own build's download of this launcher keeps: the test door's in tests, the
    /// released one otherwise.
    fn own_conduct(&self) -> fetch::Conduct {
        #[cfg(test)]
        if let Some(door) = &self.source_door {
            return door.conduct.clone();
        }
        fetch::Conduct::RELEASED
    }

    /// The card maker this computer's card has, for larp's own file rule.
    fn own_maker(&self) -> Option<CardMaker> {
        self.known_card.as_ref().and_then(CardMaker::of)
    }

    /// The data folder judged against both game paths as they are now, for an install or removal
    /// to write into; else why it cannot be, under the build's card.
    fn judged_for(&mut self, build: &Build) -> Option<DataFolder> {
        self.save();
        let judged = self.state.as_mut()?.judge();
        match judged {
            Ok(data) => Some(data),
            Err(error) => {
                self.log_data_folder(&error);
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
    /// the person has not answered with install yet is installed only with `warned`; a build the
    /// list does not offer here installs only after the try question's yes.
    pub(super) fn install_build(&mut self, build: &BuildRef, consent: &str, warned: bool) {
        self.install_answered(build, consent, warned, false);
    }

    /// Installs the build the person answered the try question about with yes: the yes is kept
    /// for this source, with the install warning's yes, before anything can fail. The same yes
    /// answers the question about a version the list calls broken.
    pub(super) fn try_build(&mut self, build: &BuildRef, consent: &str) {
        if !self.play_broken(build, consent) {
            self.install_answered(build, consent, true, true);
        }
    }

    fn install_answered(&mut self, build: &BuildRef, consent: &str, warned: bool, tried: bool) {
        if self.builds_unavailable().is_some() || self.shelf.work.is_some() {
            return;
        }
        let Some(entry) = self.consented(build, consent) else {
            return;
        };
        if self.dropped(&entry, None).is_some() {
            return;
        }
        if own::is_own_id(&entry.id) {
            self.install_own_build(entry, warned);
            return;
        }
        let id = entry.id.clone();
        // The window asks first; an install that gets here unasked does nothing. A build that
        // fits needs no try yes, and a try yes answers nothing about a build that fits now.
        let source = Source::of(&entry);
        let allowed = match self.standing_of(&entry) {
            Some(builds::Standing::Fits) => !tried,
            Some(builds::Standing::MayTry(_)) => tried,
            Some(builds::Standing::Tried(_)) => true,
            None => false,
        };
        if !allowed {
            return;
        }
        let confirmed = self.more.warned_sources.get(&id) == Some(&source);
        if !warned && !confirmed {
            return;
        }
        // The yes is kept the moment the question is answered, before anything can fail.
        let tried_here = self.more.tried_sources.get(&id) == Some(&source);
        if (warned && !confirmed) || (tried && !tried_here) {
            if warned && !confirmed {
                self.more.warned_sources.insert(id.clone(), source.clone());
            }
            if tried && !tried_here {
                self.more.tried_sources.insert(id.clone(), source.clone());
            }
            self.touched = true;
            self.save();
        }
        self.bump_stamp(&id);
        // An installed build needs no download: the yes alone makes it usable, and a start
        // refused for want of its files is looked at again.
        if tried && self.installed_build(&entry).is_some() {
            self.shelf.problems.remove(&id);
            self.files_looked_for();
            return;
        }
        let Some(data) = self.judged_for(&entry) else {
            return;
        };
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
        let updates = self.updates.clone();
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
            if is_dropped(updates.as_deref(), &entry, &release.version) {
                drop(data);
                tell(Worked::LookupFailed(LookupError::Cancelled));
                return;
            }
            let installed = install(&data, &entry, &release, &cancel, &mut |progress| {
                tell(Worked::Progress(progress));
            });
            drop(data);
            tell(Worked::Installed(installed));
        });
    }

    /// Installs an own build's release, or its update or repair: with the archive the card offers
    /// when there is one, else after asking its maker for the newest release. A card without its
    /// yes asks first; the yes is kept at once in the entry and INSTALL asks nothing more. When
    /// the release holds several programs the install waits for the pick.
    fn install_own_build(&mut self, entry: Build, warned: bool) {
        let id = entry.id.clone();
        let confirmed = self
            .more
            .own_builds
            .find_id(&id)
            .is_some_and(|entry| entry.confirmed);
        if !warned && !confirmed {
            return;
        }
        if warned && !confirmed && !self.own_confirmed_now(&id) {
            return;
        }
        self.bump_stamp(&id);
        let Some(data) = self.judged_for(&entry) else {
            return;
        };
        self.shelf.problems.remove(&id);
        let source = Source::of(&entry);
        let known = self
            .shelf
            .own_newest
            .get(&id)
            .filter(|(stored, _)| *stored == source)
            .map(|(_, choice)| choice.clone());
        let rule = self.own_entry(&id).and_then(|entry| entry.file_rule);
        let number = self.next_build_number();
        let cancel = Cancel::default();
        let sender = self.sender.clone();
        let pace = self.own_pace();
        let conduct = self.own_conduct();
        let maker = self.own_maker();
        let work = Work {
            number,
            consent: self.consent_now(&entry),
            build: entry.clone(),
            data: data.clone(),
            removing: false,
            cancel: cancel.clone(),
            progress: None,
        };
        let updates = self.updates.clone();
        self.begin_build_work(work, move || {
            let tell = |worked| deliver(&sender, Message::BuildWorked(number, worked));
            let choice = match known {
                Some(choice) => choice,
                None => {
                    let answer = builds::own_lookup_with(
                        &pace,
                        &entry,
                        rule.as_ref(),
                        builds::THIS_SYSTEM,
                        maker,
                        &cancel,
                    );
                    match answer {
                        Ok(lookup) => {
                            let chosen = lookup.chosen.clone();
                            tell(Worked::OwnFound(Box::new(lookup)));
                            match chosen {
                                Some(choice) => choice,
                                None => {
                                    drop(data);
                                    return;
                                }
                            }
                        }
                        Err(error) => {
                            drop(data);
                            tell(Worked::OwnLookupFailed(Box::new(error)));
                            return;
                        }
                    }
                }
            };
            if is_dropped(updates.as_deref(), &entry, &choice.release.version) {
                drop(data);
                tell(Worked::OwnLookupFailed(Box::new(LookupError::Cancelled)));
                return;
            }
            let installed = builds::install_own_with(
                &conduct,
                data.path(),
                &entry,
                &choice,
                &cancel,
                &mut |progress| {
                    tell(Worked::Progress(progress));
                },
            );
            drop(data);
            tell(Worked::OwnInstalled(Box::new(installed)));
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
        if own::is_own_id(&entry.id) {
            self.remove_own_build(entry);
            return;
        }
        let id = card_key(&entry);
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

    /// Removes an own build's files and its card, installed or not, pending or not. On success the
    /// entry and its yes go; while it was the played build the official larp plays from then on.
    fn remove_own_build(&mut self, entry: Build) {
        let id = entry.id.clone();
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
            let removed = builds::remove(&data, &entry);
            drop(data);
            deliver(
                &sender,
                Message::BuildWorked(number, Worked::Removed(removed)),
            );
        });
    }

    /// Completes the install of the own build `build` that waited for its program: writes its
    /// installation record with `program` and keeps it in the entry.
    pub(super) fn pick_own_program(&mut self, build: &BuildRef, program: &str) {
        if self.builds_unavailable().is_some() || self.shelf.work.is_some() {
            return;
        }
        let BuildRef::Id(id) = build else {
            return;
        };
        let Some(entry) = self.own_build_of(id) else {
            return;
        };
        let Some(data) = self.judged_for(&entry) else {
            return;
        };
        let id = entry.id.clone();
        self.bump_stamp(&id);
        self.shelf.problems.remove(&id);
        let program = program.to_owned();
        let number = self.next_build_number();
        let sender = self.sender.clone();
        let work = Work {
            number,
            consent: self.consent_now(&entry),
            build: entry.clone(),
            data: data.clone(),
            removing: false,
            cancel: Cancel::default(),
            progress: None,
        };
        self.begin_build_work(work, move || {
            let installed = builds::pick_own_program(&data, &entry, &program);
            drop(data);
            deliver(
                &sender,
                Message::BuildWorked(number, Worked::Installed(installed)),
            );
        });
    }

    /// Keeps the yes of the own build `repository` that the person answered ADD to and asks its
    /// maker for its newest release.
    fn own_added(&mut self, repository: &str) {
        let Some(entry) = self.more.own_builds.find_repository(repository).cloned() else {
            return;
        };
        let maker = self.own_maker();
        self.shelf.own_asked.insert(entry.id(), maker);
        self.ask_own_maker(&entry);
        self.look_at_builds();
    }

    /// Asks the maker of each own build whose card stands in this window for its newest release,
    /// installed or not: once per maker the window knows, and again after the card was removed
    /// and added again. A person's yes and every refresh ask on their own.
    fn sync_own_looks(&mut self) {
        if self.state.is_none() {
            return;
        }
        let entries: Vec<OwnBuild> = self.more.own_builds.iter().cloned().collect();
        let present: BTreeSet<String> = entries.iter().map(OwnBuild::id).collect();
        self.shelf.own_asked.retain(|id, _| present.contains(id));
        let maker = self.own_maker();
        for entry in entries {
            let id = entry.id();
            if self.shelf.own_asked.get(&id) == Some(&maker) {
                continue;
            }
            self.shelf.own_asked.insert(id, maker);
            self.ask_own_maker(&entry);
        }
    }

    /// Asks the maker of the own build `entry` for its newest release, beside the window.
    fn ask_own_maker(&mut self, entry: &OwnBuild) {
        let id = entry.id();
        let Some(build) = entry.build().filter(|build| self.asks_maker(build)) else {
            return;
        };
        let repository = entry.repository.clone();
        let source = Source::of(&build);
        let rule = entry.file_rule.clone();
        let pace = self.own_pace();
        let maker = self.own_maker();
        let stamp = self.stamp(&id);
        let sender = self.sender.clone();
        self.spawn("own build look", move || {
            let answer = builds::own_lookup_with(
                &pace,
                &build,
                rule.as_ref(),
                builds::THIS_SYSTEM,
                maker,
                &Cancel::default(),
            );
            deliver(
                &sender,
                Message::OwnLooked(id, repository, source, maker, stamp, Box::new(answer)),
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
        let (id, source) = (card_key(&build), Source::of(&build));
        let current = self.work_current(&build, &consent);
        let own = own::is_own_id(&build.id);
        match worked {
            Worked::Found(release) => {
                if current {
                    self.remember_newest(&id, &source, release);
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
            Worked::OwnFound(lookup) => {
                if current {
                    self.apply_own_lookup(&id, &source, *lookup);
                }
            }
            Worked::OwnLookupFailed(error) => {
                self.shelf.work = None;
                self.bump_stamp(&id);
                if current {
                    self.own_lookup_failed(&id, &source, &error);
                } else if !matches!(*error, LookupError::Cancelled) {
                    self.log("the look-up of a build", &error);
                }
            }
            Worked::Progress(progress) => {
                if let Some(work) = self.shelf.work.as_mut() {
                    work.progress = Some(progress);
                }
            }
            Worked::Installed(installed) => {
                self.shelf.work = None;
                self.bump_stamp(&id);
                match installed {
                    Ok(installed) => {
                        if own {
                            let program = path_text(&installed.executable);
                            if self.more.own_builds.set_program(&id, &program) {
                                self.touched = true;
                                self.save();
                            }
                        }
                        if current {
                            self.shelf.problems.remove(&id);
                            if let Some(seen) = &mut self.shelf.seen {
                                seen.installed.insert(id.clone(), installed);
                                if own {
                                    seen.own_pending.remove(&id);
                                    seen.own_files.insert(id.clone(), true);
                                }
                            }
                            self.shelf.file_open.remove(&id);
                            self.files_looked_for();
                            if own {
                                // The system check judged the larp of the first Play while the
                                // own build was missing; it asks again now it is there.
                                self.start_check();
                            }
                        }
                    }
                    // The version before stays, and the card says what it said before; only an
                    // own build's card says the download was cancelled.
                    Err(InstallError::Cancelled) => {
                        if current && own {
                            self.shelf.problems.insert(
                                id,
                                Problem {
                                    source,
                                    target: self.data_folder(),
                                    sentence: words::LARP_DOWNLOAD_CANCELLED.to_owned(),
                                },
                            );
                        }
                    }
                    Err(error) => {
                        self.log("the install of a build", &error);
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
            Worked::OwnInstalled(installed) => {
                self.shelf.work = None;
                self.bump_stamp(&id);
                match *installed {
                    Ok(OwnInstall::Installed(installed)) => {
                        let program = path_text(&installed.executable);
                        if self.more.own_builds.set_program(&id, &program) {
                            self.touched = true;
                            self.save();
                        }
                        if current {
                            self.shelf.problems.remove(&id);
                            if let Some(seen) = &mut self.shelf.seen {
                                seen.installed.insert(id.clone(), installed);
                                seen.own_pending.remove(&id);
                                seen.own_files.insert(id.clone(), true);
                            }
                            self.shelf.file_open.remove(&id);
                            self.files_looked_for();
                            self.start_check();
                        }
                    }
                    Ok(OwnInstall::ChooseProgram { programs }) => {
                        if current {
                            self.shelf.problems.remove(&id);
                            if let Some(seen) = &mut self.shelf.seen {
                                seen.own_pending.insert(id.clone(), programs);
                                seen.own_files.insert(id.clone(), true);
                            }
                        }
                    }
                    Err(InstallError::Cancelled) => {
                        if current {
                            self.shelf.problems.insert(
                                id,
                                Problem {
                                    source,
                                    target: self.data_folder(),
                                    sentence: words::LARP_DOWNLOAD_CANCELLED.to_owned(),
                                },
                            );
                        }
                    }
                    Err(error) => {
                        self.log("the install of a build", &error);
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
                        if own {
                            self.own_removed(&id);
                        }
                        if current {
                            self.shelf.problems.remove(&id);
                            if let Some(seen) = &mut self.shelf.seen {
                                seen.installed.remove(&id);
                                if own {
                                    seen.own_pending.remove(&id);
                                    seen.own_files.remove(&id);
                                }
                            }
                            self.files_looked_for();
                        }
                    }
                    Err(error) => {
                        self.log("the removal of a build", &error);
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

    /// Takes the own build `id` and its yes out of the settings once its files are gone; while it
    /// was the played build the official larp plays from then on.
    fn own_removed(&mut self, id: &str) {
        let was_played = self.more.build.as_deref() == Some(id);
        let removed = self.more.own_builds.remove(id).is_some();
        if was_played {
            self.more.build = None;
        }
        if removed || was_played {
            self.touched = true;
            self.save();
        }
        self.shelf.own_looks.remove(id);
        self.shelf.own_newest.remove(id);
        self.shelf.file_open.remove(id);
        self.shelf.problems.remove(id);
        self.shelf.consents.remove(id);
        self.shelf.own_asked.remove(id);
        if was_played {
            self.forget_kept_play();
            self.start_check();
        }
    }

    /// Keeps what an own build's look-up found: its rows, the archive it chose, and the file rule
    /// the lookup itself set.
    fn apply_own_lookup(&mut self, id: &str, source: &Source, lookup: OwnLookup) {
        if !self.source_matches(id, source) {
            return;
        }
        self.shelf.problems.remove(id);
        if let Some(rule) = &lookup.store_rule
            && self.more.own_builds.set_rule(id, rule.clone())
        {
            self.touched = true;
            self.save();
        }
        if let Some(choice) = lookup.chosen.clone() {
            self.shelf
                .own_newest
                .insert(id.to_owned(), (source.clone(), choice));
        } else {
            self.shelf.own_newest.remove(id);
        }
        self.shelf
            .own_looks
            .insert(id.to_owned(), (source.clone(), lookup));
    }

    /// Why a look-up of the own build `id` found nothing to offer, under its card while the
    /// settings still name the entry it was asked for.
    fn own_lookup_failed(&mut self, id: &str, source: &Source, error: &LookupError) {
        if matches!(error, LookupError::Cancelled) {
            return;
        }
        self.log("the look-up of a build", error);
        if !self.source_matches(id, source) {
            return;
        }
        if error.withdraws_offer() {
            self.shelf.own_newest.remove(id);
            self.shelf.own_looks.remove(id);
        }
        let sentence = words::own_lookup_error(error, &self.own_label(id));
        let unanswered = &mut self.shelf.unanswered;
        unanswered.insert(id.to_owned(), sentence.clone());
        self.shelf.problems.insert(
            id.to_owned(),
            Problem {
                source: source.clone(),
                target: self.data_folder(),
                sentence,
            },
        );
    }

    /// What a look-up of the own build `id` of this repository answered, asked for it on its own.
    pub(super) fn own_looked(
        &mut self,
        id: &str,
        repository: &str,
        source: &Source,
        maker: Option<CardMaker>,
        stamp: u64,
        answer: Result<OwnLookup, LookupError>,
    ) {
        let Some(entry) = self.own_entry(id) else {
            return;
        };
        if !own::same_repository(&entry.repository, repository) {
            return;
        }
        if maker != self.own_maker() {
            return;
        }
        if stamp != self.stamp(id) {
            // Something changed since the question was asked: the answer is stale, ask again.
            self.ask_own_maker(&entry);
            return;
        }
        match answer {
            Ok(lookup) => self.apply_own_lookup(id, source, lookup),
            Err(error) => self.own_lookup_failed(id, source, &error),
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
        let unanswered = &mut self.shelf.unanswered;
        unanswered.insert(id.to_owned(), sentence.clone());
        self.shelf.problems.insert(
            id.to_owned(),
            Problem {
                source: source.clone(),
                target: self.data_folder(),
                sentence,
            },
        );
    }

    /// Asks the maker of each build it would ask for its newest release, one after the other beside
    /// the window: the builds that fit and the tried ones that are installed, never a gray one,
    /// and every own build the settings read, installed or not. From the settings' own list at
    /// the check's start, the same answers under the same stamp.
    pub(super) fn check_builds(&mut self) {
        if self.builds_unavailable().is_some()
            || self.shelf.check.is_some()
            || self.shelf.work.is_some()
        {
            return;
        }
        let mut asked: Vec<Build> = self
            .listed_builds()
            .into_iter()
            .filter(|build| self.asks_maker(build))
            .collect();
        let own: Vec<(Build, Option<FileRule>)> = self
            .more
            .own_builds
            .iter()
            .filter_map(|entry| {
                let rule = entry.file_rule.clone();
                Some((entry.build()?, rule))
            })
            .filter(|(build, _)| self.asks_maker(build))
            .collect();
        asked.extend(own.iter().map(|(build, _)| build.clone()));
        if asked.is_empty() {
            return;
        }
        let looking = asked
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
        let pace = self.own_pace();
        let maker = self.own_maker();
        let check = {
            let cancel = cancel.clone();
            move || {
                for build in asked {
                    if cancel.is_cancelled() {
                        break;
                    }
                    if own::is_own_id(&build.id) {
                        let rule = own
                            .iter()
                            .find(|(known, _)| known.id == build.id)
                            .and_then(|(_, rule)| rule.clone());
                        let answer = builds::own_lookup_with(
                            &pace,
                            &build,
                            rule.as_ref(),
                            builds::THIS_SYSTEM,
                            maker,
                            &cancel,
                        );
                        deliver(
                            &sender,
                            Message::LookedUpOwn(
                                number,
                                build.id,
                                build.repository,
                                maker,
                                Box::new(answer),
                            ),
                        );
                    } else {
                        let answer = look_up(&build, &cancel);
                        deliver(
                            &sender,
                            Message::LookedUp(number, build.id, build.repository, answer),
                        );
                    }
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

    /// What a look-up of the check of this number answered for the own build `id`.
    pub(super) fn own_looked_up(
        &mut self,
        number: u64,
        id: &str,
        repository: &str,
        maker: Option<CardMaker>,
        answer: Result<OwnLookup, LookupError>,
    ) {
        if self.shelf.check.as_ref().map(|(check, _)| *check) != Some(number) {
            return;
        }
        if maker != self.own_maker() {
            return;
        }
        let Some((consent, baseline)) = self.shelf.looking.remove(id) else {
            return;
        };
        let source = consent.source;
        if source.repository != repository || consent.target != self.data_folder() {
            return;
        }
        let fresh = self.stamp(id) == baseline && self.source_matches(id, &source);
        match answer {
            Ok(lookup) => {
                if fresh {
                    self.apply_own_lookup(id, &source, lookup);
                }
            }
            Err(error) => {
                if fresh {
                    self.own_lookup_failed(id, &source, &error);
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

    /// Opens the ADD BUILD box.
    pub(super) fn open_add_build(&mut self) {
        self.shelf.add_open = true;
    }

    /// Closes the ADD BUILD box and forgets its link, refusal and question.
    pub(super) fn close_add_build(&mut self) {
        self.shelf.add_open = false;
        self.shelf.add_link.clear();
        self.shelf.add_refused.clear();
        self.shelf.add_question = None;
    }

    /// The ADD button or Enter of the ADD BUILD box, with the field's text: refuses a link that is
    /// no repository link under the field, opens the card a link already there belongs to, and
    /// asks the question before any host is asked for a new one.
    pub(super) fn add_own_build(&mut self, text: &str) {
        if self.state.is_none() {
            return;
        }
        text.clone_into(&mut self.shelf.add_link);
        let Some(repository) = own::repository_link(text) else {
            self.shelf.add_refused = words::larp_link_refused();
            self.shelf.add_question = None;
            return;
        };
        let dropped = own::build_of(&repository, None).and_then(|build| self.dropped(&build, None));
        if let Some(entry) = dropped {
            self.shelf.add_refused = match entry.reason {
                Reason::Malware => words::blocked(&entry.text),
                Reason::Broken | Reason::Discontinued => entry.text,
            };
            self.shelf.add_question = None;
            return;
        }
        self.shelf.add_refused.clear();
        if let Some(card) = self.card_of_repository(&repository) {
            self.close_add_build();
            self.shelf.reveal = self.shelf.reveal.wrapping_add(1);
            self.shelf.reveal_target = Some(card);
            return;
        }
        let name = own::name_of(&repository);
        let inside = cfg!(target_os = "linux") && !self.more.sandbox_off;
        self.shelf.add_question = Some(BuildQuestion {
            repository: repository.clone(),
            title: words::add_build_title(&name),
            text: words::add_build_warning(&repository, inside),
        });
    }

    /// The card whose repository `repository` already is: a build of the list in use, the
    /// official larp, or an own build.
    fn card_of_repository(&self, repository: &str) -> Option<BuildRef> {
        if let Some(build) = self
            .listed_builds()
            .into_iter()
            .find(|build| own::same_repository(&build.repository, repository))
        {
            return Some(BuildRef::Id(build.id));
        }
        if let Some(updates) = &self.updates {
            let official = updates.with_lists(|lists| own::official_links(lists.current()));
            if official
                .iter()
                .any(|link| own::same_repository(link, repository))
            {
                return Some(BuildRef::Official);
            }
        }
        self.more
            .own_builds
            .find_repository(repository)
            .map(|entry| BuildRef::Id(entry.id()))
    }

    /// The answer to the ADD BUILD question: ADD keeps the entry with its yes at once and asks
    /// its maker; CANCEL returns to the box with its link.
    pub(super) fn answer_add_build(&mut self, yes: bool) {
        if self.state.is_none() {
            return;
        }
        let Some(question) = self.shelf.add_question.take() else {
            return;
        };
        if !yes {
            return;
        }
        let Some(repository) = self.more.own_builds.add(&question.repository, true) else {
            return;
        };
        self.touched = true;
        self.save();
        self.close_add_build();
        self.own_added(&repository);
    }

    /// A press on the file row `name` of the own build `build`: keeps the file rule it names and
    /// the release it gives; nothing is downloaded by the press.
    pub(super) fn pick_own_file(&mut self, build: &BuildRef, name: &str) {
        if self.state.is_none() {
            return;
        }
        let BuildRef::Id(id) = build else {
            return;
        };
        let Some(source) = self.own_build_of(id).map(|build| Source::of(&build)) else {
            return;
        };
        let Some((lookup_source, lookup)) = self.shelf.own_looks.get(id).cloned() else {
            return;
        };
        if lookup_source != source {
            return;
        }
        let (Some(choice), Some(rule)) = (lookup.pick(name), lookup.rule_of(name)) else {
            return;
        };
        if self.more.own_builds.set_rule(id, rule) {
            self.touched = true;
            self.save();
        }
        self.shelf.own_newest.insert(id.clone(), (source, choice));
        self.shelf.file_open.remove(id);
        self.shelf.problems.remove(id);
        self.bump_stamp(id);
        self.files_looked_for();
    }

    /// The OTHER FILE button of the own build `build`: shows its file rows again.
    pub(super) fn other_own_file(&mut self, build: &BuildRef) {
        let BuildRef::Id(id) = build else {
            return;
        };
        self.shelf.file_open.insert(id.clone());
    }

    /// The card an own build's entry makes, and what it carries beyond an ordinary card.
    fn own_card(&self, entry: &OwnBuild) -> Option<(BuildCard, OwnCard, Build)> {
        let id = entry.id();
        let build = entry.build()?;
        let source = Source::of(&build);
        let target = self.data_folder();
        let installed = self.installed_build(&build);
        let seen = self
            .shelf
            .seen
            .as_ref()
            .filter(|seen| Some(&seen.target) == target.as_ref());
        let pending = seen.and_then(|seen| seen.own_pending.get(&id)).cloned();
        let has_files = seen
            .and_then(|seen| seen.own_files.get(&id).copied())
            .unwrap_or(false)
            || installed.is_some();
        let lookup = self
            .shelf
            .own_looks
            .get(&id)
            .filter(|(stored, _)| *stored == source)
            .map(|(_, lookup)| lookup);
        let newest = self
            .shelf
            .own_newest
            .get(&id)
            .filter(|(stored, _)| *stored == source)
            .map(|(_, choice)| choice);
        let newest_version = newest.map(|choice| choice.release.version.as_str());
        let unoffered = newest_version.and_then(|version| self.dropped(&build, Some(version)));
        let newest = newest.filter(|_| unoffered.is_none());
        let offer = if let (Some(choice), Some(data_folder)) = (newest, self.data_folder()) {
            builds::own_offer(&data_folder, &build, choice, installed)
        } else {
            None
        }
        .map(|offer| BuildOffer {
            version: offer.version,
            size: offer.size,
            repair: installed.is_some_and(|installed| installed.damaged),
            changed: offer.changed,
        });
        let file_open = self.shelf.file_open.contains(&id);
        let file_choice = lookup.and_then(|lookup| {
            let asking = lookup.chosen.is_none() && newest.is_none();
            (file_open || asking).then(|| {
                let version =
                    (lookup.chosen.is_none() && lookup.had_rule).then(|| lookup.version.clone());
                FileChoice {
                    title: words::file_choice_title(version.as_deref()),
                    rows: lookup
                        .rows
                        .iter()
                        .map(|row| FileRow {
                            name: row.name.clone(),
                            size: row.size,
                        })
                        .collect(),
                }
            })
        });
        let rule_chooses_names = !matches!(entry.file_rule, Some(FileRule::Larp) | None);
        let other_file = lookup.is_some_and(|lookup| lookup.rows.len() > 1)
            && newest.is_some()
            && rule_chooses_names
            && offer.is_some()
            && file_choice.is_none()
            && pending.is_none();
        let work = match &self.shelf.work {
            Some(work)
                if work.build.id == id
                    && Source::of(&work.build) == source
                    && work.consent.target == target =>
            {
                Some(work.shown())
            }
            _ => self
                .shelf
                .looking
                .get(&id)
                .is_some_and(|(asked, baseline)| {
                    asked.source == source && asked.target == target && *baseline == self.stamp(&id)
                })
                .then_some(BuildWork::LookingUp),
        };
        let played = self.more.build.as_deref() == Some(id.as_str());
        let mut card = BuildCard {
            id: BuildRef::Id(id.clone()),
            name: entry.name(),
            line: entry.line(),
            source: BuildSource::Own,
            version: installed.map(|installed| installed.version.clone()),
            installed: installed.is_some(),
            offer,
            ask_first: !entry.confirmed,
            work,
            problem: self.own_problem(&id, &source),
            gray: false,
            reason: String::new(),
            sentence: String::new(),
        };
        if let Some(entry) = self.dropped_card(&build, installed, unoffered) {
            show_dropped(&mut card, entry, &self.shelf.unanswered);
        }
        let own_card = OwnCard {
            file_choice: file_choice.filter(|_| !card.gray),
            program_choice: pending.filter(|_| !card.gray),
            other_file,
            confirmed: entry.confirmed,
            remove_title: words::own_remove_title(&entry.label()),
            remove_text: words::own_remove_text(has_files, played),
        };
        Some((card, own_card, build))
    }

    /// The entry a card shows: the one about the installed version, or about what there is to
    /// install, which is `unoffered` where the newest release is one that an entry hits.
    fn dropped_card(
        &self,
        build: &Build,
        installed: Option<&Installed>,
        unoffered: Option<Dropped>,
    ) -> Option<Dropped> {
        match installed {
            Some(installed) => self.dropped(build, Some(&installed.version)),
            None => unoffered.or_else(|| self.dropped(build, None)),
        }
    }

    /// The ADD BUILD box's state for the screen.
    fn add_shown(&self) -> AddBuild {
        AddBuild {
            open: self.shelf.add_open,
            link: self.shelf.add_link.clone(),
            refused: self.shelf.add_refused.clone(),
            question: self.shelf.add_question.clone(),
        }
    }

    /// The builds as the cards show them, and which one Play starts: the official larp, the builds
    /// that fit, the own builds in the order added, the ones that do not (gray or tried) in the
    /// list's order, the installations no list or setting names any more, the "Soon" entries, and
    /// a chosen build that no list names and that is not installed.
    pub(super) fn builds_shown(&mut self) -> Builds {
        self.ask_about_broken();
        self.sync_own_looks();
        let listed = self.listed_builds();
        let soon: Vec<list::Soon> = self.updates.as_ref().map_or_else(Vec::new, |updates| {
            updates.with_lists(|lists| lists.current().soon.clone())
        });
        let target = self.data_folder();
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
        // Two sources of one build have one card: the second's comes once the first is removed.
        let mut keys: BTreeSet<String> = listed.iter().map(card_key).collect();
        let leftovers: Vec<builds::Unlisted> = leftovers
            .into_iter()
            .filter(|leftover| keys.insert(card_key(&leftover.build)))
            .collect();
        let soon = soon.iter().filter(|entry| !keys.contains(&entry.id));
        // Each listed build shows as fitting, gray or tried; one whose card the first check has
        // not decided yet, or that the list drops, is hidden unless it is chosen or installed.
        let chosen_id = self.more.build.clone();
        let (mut fitting, mut other) = (Vec::new(), Vec::new());
        for build in &listed {
            let chosen = chosen_id.as_ref() == Some(&build.id);
            if !chosen
                && self.installed_build(build).is_none()
                && self.dropped(build, None).is_some()
            {
                continue;
            }
            match self.standing_of(build) {
                Some(standing) if standing.fits() => fitting.push((build.clone(), Some(standing))),
                Some(standing) => other.push((build.clone(), Some(standing))),
                None if chosen_id.as_deref() == Some(build.id.as_str()) => {
                    other.push((build.clone(), None));
                }
                None => {}
            }
        }
        // A chosen build the list no longer names and nobody has installed keeps its name.
        let unlisted = chosen_id.filter(|id| !own::is_own_id(id) && !keys.contains(id));
        let mut cards = vec![BuildCard::official(
            official.as_ref().map(|(version, _)| version.clone()),
            official.is_some_and(|(_, there)| there),
        )];
        let mut consents = vec![String::new()];
        let mut ids: Vec<Option<String>> = vec![None];
        let mut work_shown = cards.first().is_some_and(|card| {
            matches!(
                card.work,
                Some(BuildWork::Starting | BuildWork::Installing(_) | BuildWork::Removing)
            )
        });
        let busy_work = |card: &BuildCard| {
            matches!(
                card.work,
                Some(BuildWork::Starting | BuildWork::Installing(_) | BuildWork::Removing)
            )
        };
        for (build, standing) in &fitting {
            let card = self.build_card(build, standing.as_ref());
            work_shown |= busy_work(&card);
            ids.push(Some(build.id.clone()));
            cards.push(card);
            let consent = self.card_consent(build);
            consents.push(consent);
        }
        // The own builds the settings read, in the order added, after the builds that fit.
        let own_entries: Vec<OwnBuild> = self.more.own_builds.iter().cloned().collect();
        let mut own_cards = BTreeMap::new();
        for entry in &own_entries {
            let Some((card, own, build)) = self.own_card(entry) else {
                continue;
            };
            work_shown |= busy_work(&card);
            let index = cards.len();
            ids.push(Some(build.id.clone()));
            cards.push(card);
            own_cards.insert(index, own);
            let consent = self.card_consent(&build);
            consents.push(consent);
        }
        for (build, standing) in &other {
            let card = self.build_card(build, standing.as_ref());
            work_shown |= busy_work(&card);
            ids.push(Some(build.id.clone()));
            cards.push(card);
            let consent = self.card_consent(build);
            consents.push(consent);
        }
        // An installation no list names any more, which goes on as a choice for Play, or one a
        // removed own build left behind, which is none. Both are removable.
        for leftover in &leftovers {
            let is_own = builds::is_repository_larp_build(&leftover.build);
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
            let mut card = BuildCard {
                id: BuildRef::Id(key.clone()),
                name: if is_own {
                    own::label_of(&leftover.build.repository)
                } else {
                    self.installed_name(&key)
                },
                line: String::new(),
                source: if is_own {
                    BuildSource::Unlisted
                } else {
                    BuildSource::Maker
                },
                version,
                installed,
                offer: None,
                ask_first: false,
                work: None,
                problem,
                gray: false,
                reason: String::new(),
                sentence: String::new(),
            };
            if let Some(entry) = self.dropped(&leftover.build, Some(&leftover.installed.version)) {
                show_dropped(&mut card, entry, &self.shelf.unanswered);
            }
            cards.push(card);
            ids.push(Some(key));
            consents.push(self.card_consent(&leftover.build));
        }
        // A "Soon" entry is a gray card with nothing to ask, download, choose or keep.
        for entry in soon {
            cards.push(BuildCard {
                id: BuildRef::Id(entry.id.clone()),
                name: entry.name.clone(),
                line: entry.line.clone().unwrap_or_default(),
                source: BuildSource::Soon,
                version: None,
                installed: false,
                offer: None,
                ask_first: false,
                work: None,
                problem: None,
                gray: true,
                reason: String::new(),
                sentence: String::new(),
            });
            ids.push(None);
            consents.push(String::new());
        }
        if let Some(id) = unlisted {
            let mut card = BuildCard {
                id: BuildRef::Id(id.clone()),
                name: self.installed_name(&id),
                line: String::new(),
                source: BuildSource::Unlisted,
                version: None,
                installed: false,
                offer: None,
                ask_first: false,
                work: None,
                problem: Some(words::BUILD_NOT_LISTED.to_owned()),
                gray: false,
                reason: String::new(),
                sentence: String::new(),
            };
            let entry = self.updates.as_ref().and_then(|updates| {
                updates.with_lists(|lists| lists.current().dropped_build(&id, None, None).cloned())
            });
            if let Some(entry) = entry {
                card.problem.take_if(|_| entry.reason == Reason::Malware);
                show_dropped(&mut card, entry, &self.shelf.unanswered);
            }
            cards.push(card);
            ids.push(Some(id));
            consents.push(String::new());
        }
        let chosen = ids
            .iter()
            .position(|known| *known == self.more.build)
            .unwrap_or(ids.len());
        // No card stands for the chosen build: its own entry cannot be read, and Play's card names
        // it by the one-line name the line beside Play uses.
        let chosen_missing = if chosen == ids.len() {
            self.more.build.as_deref().map(|id| {
                if own::is_own_id(id) {
                    self.own_label(id)
                } else {
                    self.installed_name(id)
                }
            })
        } else {
            None
        };
        let reveal_card = self.shelf.reveal_target.as_ref().and_then(|want| {
            ids.iter().position(|known| match want {
                BuildRef::Official => known.is_none(),
                BuildRef::Id(id) => known.as_deref() == Some(id.as_str()),
            })
        });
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
            chosen_missing,
            sheet: self.shelf.sheet,
            unavailable,
            checking: self.shelf.check.is_some(),
            busy,
            hidden_work,
            own: own_cards,
            add: self.add_shown(),
            reveal: self.shelf.reveal,
            reveal_card,
            broken_asked: self.shelf.broken_asked,
        }
    }

    /// One card of a build the list names, as its standing here and what the data folder holds
    /// of it make it.
    fn build_card(&self, build: &Build, standing: Option<&builds::Standing>) -> BuildCard {
        let id = build.id.clone();
        let source = Source::of(build);
        let target = self.data_folder();
        let installed = self.installed_build(build);
        let chosen = self.more.build.as_deref() == Some(id.as_str());
        let (gray, reason, sentence) = match standing {
            Some(builds::Standing::Fits) => (false, String::new(), String::new()),
            Some(builds::Standing::Tried(fit)) => {
                // The yes alone leaves the card gray until the build is installed as well.
                let gray = installed.is_none();
                let sentence = if gray && chosen {
                    words::build_chosen_reason(fit)
                } else {
                    String::new()
                };
                (gray, words::build_reason(fit), sentence)
            }
            Some(builds::Standing::MayTry(fit)) => {
                let sentence = if chosen {
                    words::build_chosen_reason(fit)
                } else {
                    String::new()
                };
                (true, words::build_reason(fit), sentence)
            }
            // Before the first check has ended: the chosen build whose card the check has not
            // decided keeps its card with name and line, without a reason, a sentence or a button.
            None => (true, String::new(), String::new()),
        };
        let newest = self.shelf.newest.get(&id);
        let newest = newest
            .filter(|(stored, _)| *stored == source)
            .map(|(_, release)| release);
        let unoffered = newest.and_then(|release| self.dropped(build, Some(&release.version)));
        let offer = if gray || unoffered.is_some() {
            None
        } else {
            newest
                .and_then(|release| builds::offer(release, installed))
                .map(|offer| BuildOffer {
                    version: offer.version,
                    size: offer.size,
                    repair: installed.is_some_and(|installed| installed.damaged),
                    changed: offer.changed,
                })
        };
        let work = match &self.shelf.work {
            Some(work)
                if work.build.id == id
                    && Source::of(&work.build) == source
                    && work.consent.target == target =>
            {
                Some(work.shown())
            }
            _ => self
                .shelf
                .looking
                .get(&id)
                .is_some_and(|(asked, baseline)| {
                    asked.source == source && asked.target == target && *baseline == self.stamp(&id)
                })
                .then_some(BuildWork::LookingUp),
        };
        let ask_first = match standing {
            Some(builds::Standing::MayTry(_)) | None => true,
            Some(builds::Standing::Fits | builds::Standing::Tried(_)) => {
                self.more.warned_sources.get(&id) != Some(&source)
            }
        };
        let mut card = BuildCard {
            id: BuildRef::Id(id.clone()),
            name: build.name.clone(),
            line: build.line.clone(),
            source: BuildSource::Maker,
            version: installed.map(|installed| installed.version.clone()),
            installed: installed.is_some(),
            offer,
            ask_first,
            work,
            problem: self
                .shelf
                .problems
                .get(&id)
                .filter(|problem| problem.source == source && problem.target == target)
                .map(|problem| problem.sentence.clone()),
            gray,
            reason,
            sentence,
        };
        if let Some(entry) = self.dropped_card(build, installed, unoffered) {
            show_dropped(&mut card, entry, &self.shelf.unanswered);
        }
        card
    }
}

/// A path below a release root with `/` between its parts, as the entries keep them.
fn path_text(path: &std::path::Path) -> String {
    path.components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(all(test, target_os = "linux"))]
#[path = "../../../tests/unit/launcher/builds.rs"]
mod tests;

#[cfg(all(test, target_os = "linux"))]
#[path = "../../../tests/unit/launcher/own_build.rs"]
mod own_build;
