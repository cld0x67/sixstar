//! The larp's source in Settings > Sources: its repository link, the look at that repository, the
//! update offer it gives, and the ordered download addresses and list hosts the page shows. An
//! answer for a link the person replaced changes nothing on the page.

use std::path::{Path, PathBuf};

use crate::engine::builds::{self, LookupError, Update};
use crate::engine::fetch::Cancel;
use crate::engine::list::List;
use crate::engine::state::{Section as SettingsPart, SourcePart};
#[cfg(target_os = "linux")]
use crate::ui::screen::BuildWork;
use crate::ui::screen::{
    self, BuildOffer, Event, Offered, Platform, Section, SourceKind, SourceRow, SourceSettings,
    Spot,
};
use crate::ui::words;

use super::{Message, Unopened, Worker, deliver};

/// The test build's stand-in for the repository link's server and its file downloads.
#[cfg(test)]
#[derive(Clone)]
pub(super) struct SourceDoor {
    pub(super) pace: crate::engine::builds::Pace,
    pub(super) conduct: crate::engine::fetch::Conduct,
}

/// What the launcher knows of the larp's repository link: the last look, the update it offered,
/// and whether the person took it while a game ran.
#[derive(Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is an independent pending step of the link's look or download"
)]
pub(super) struct Work {
    /// Counts the looks at the repository; only the last one's answer counts.
    looks: u64,
    /// The link and data folder the state below belongs to, to notice a change of either.
    link: Option<String>,
    target: Option<PathBuf>,
    /// Whether the link was confirmed after the warning, to notice a confirmation changed.
    confirmed: bool,
    /// What the last look found or why it failed, for the link it was asked for.
    look: Option<Looked>,
    /// The update the repository offered for the link, with the data folder it was found for.
    offer: Option<(String, PathBuf, Update)>,
    /// The person took the offer while a game ran: it starts once the game has ended.
    waiting: bool,
    /// A look is wanted once no game runs and the settings are open.
    look_wanted: bool,
    /// The person asked for everything at once, and the update check they asked for asks the
    /// repository as it begins: the check of the builds that comes with it asks no second time.
    #[cfg(any(target_os = "linux", windows))]
    pub(super) asked_with_updates: bool,
    /// The person pressed INSTALL on the card before the repository answered: the download starts
    /// once its look offers a release.
    pending_take: bool,
    /// Why the last press on the link's button could not start anything, while what stopped it
    /// still stands.
    refusal: Option<String>,
}

struct Looked {
    number: u64,
    repository: String,
    target: PathBuf,
    state: LookState,
}

enum LookState {
    Running(Cancel),
    /// Why the look found no release to offer.
    Failed(String),
    /// It ended before the repository answered.
    Stopped,
    Done,
}

impl Worker {
    /// The valid repository link in the settings, normalized as `https://host/owner/name`.
    pub(super) fn larp_source_repository(&self) -> Option<String> {
        let link = self.more.sources.valid_larp_repository()?;
        builds::larp_build(link).ok().map(|build| build.repository)
    }

    /// The repository link the next start uses: a link is set, this system can start a larp from
    /// a repository (Linux alone) and no build of the signed list is chosen instead. Installed or
    /// not makes no difference.
    pub(super) fn link_for_start(&self) -> Option<String> {
        #[cfg(target_os = "linux")]
        {
            if self.more.build.is_some() {
                return None;
            }
            self.larp_source_repository()
        }
        #[cfg(not(target_os = "linux"))]
        {
            None
        }
    }

    /// The engine's refusal of the next start, in the sentence the line beside Play shows: the
    /// same answer `--play` gets from `builds::start_files`, so the line never says "Ready to
    /// play!" while the start would refuse.
    #[cfg(any(target_os = "linux", windows))]
    pub(super) fn start_refusal(&self) -> Option<crate::ui::screen::Stage> {
        let updates = self.updates.as_ref()?;
        let data_folder = self.data_folder()?;
        match self.start_files(updates, &self.more, &data_folder) {
            Ok(_) => None,
            Err(error) => {
                let maker = self.known_card.as_ref().map(|card| card.maker);
                Some(crate::ui::screen::Stage::Failed(
                    self.start_sentence(&error, maker),
                ))
            }
        }
    }

    /// Whether Storage clears a part of the data folder now.
    fn source_clear_running(&self) -> bool {
        #[cfg(any(target_os = "linux", windows))]
        {
            self.storage_stage().is_some()
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            false
        }
    }

    /// Whether the person confirmed the link in use after the warning.
    fn larp_source_confirmed(&self) -> bool {
        let Some(build) = self.larp_source_build() else {
            return false;
        };
        builds::larp_confirmed(&self.more, &build)
    }

    fn larp_source_build(&self) -> Option<crate::engine::list::Build> {
        let repository = self.larp_source_repository()?;
        builds::larp_build(&repository).ok()
    }

    /// Whether a game of this window or one started elsewhere runs.
    fn source_game_runs(&self) -> bool {
        #[cfg(any(target_os = "linux", windows))]
        {
            self.external_game.is_some() || self.job.as_ref().is_some_and(|job| job.kind.is_game())
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            false
        }
    }

    /// Notices a change of the link or the data folder, and starts or resumes what is due once no
    /// game runs and the settings are open. Called before the screen is put together.
    pub(super) fn source_sync(&mut self) {
        let link = self.larp_source_repository();
        let target = self.data_folder();
        let confirmed = link.is_some() && self.larp_source_confirmed();
        if self.larp_source.link != link
            || self.larp_source.target != target
            || self.larp_source.confirmed != confirmed
        {
            self.cancel_source_look();
            self.larp_source.look = None;
            self.larp_source.offer = None;
            self.larp_source.waiting = false;
            self.larp_source.pending_take = false;
            self.larp_source.refusal = None;
            self.larp_source.link.clone_from(&link);
            self.larp_source.target.clone_from(&target);
            self.larp_source.confirmed = confirmed;
            self.larp_source.look_wanted = confirmed;
        }
        // A refusal stands only while what stopped the press still stands, and only for the
        // blocker it named.
        if self.larp_source.refusal.is_some() {
            let blocked = self.link_blocked();
            if self.larp_source.refusal != blocked {
                self.larp_source.refusal = None;
            }
        }
        if self.source_game_runs() {
            // One look at a time, owned by the game while it runs; the game's end asks anew.
            if self.larp_source.look.is_some() {
                self.end_source_look(true);
            } else if self.larp_source_confirmed() {
                self.larp_source.look_wanted = true;
            }
            return;
        }
        if self.state.is_none() {
            return;
        }
        if self.larp_source.look_wanted {
            self.larp_source.look_wanted = false;
            self.start_source_look();
        }
        #[cfg(any(target_os = "linux", windows))]
        if self.larp_source.pending_take
            && self.source_offer_update().is_some()
            && self.builds_unavailable().is_none()
            && !self.any_build_work()
        {
            self.larp_source.pending_take = false;
            self.install_source_offer(false);
        }
        if self.larp_source.waiting {
            if self.source_offer_update().is_none() {
                self.larp_source.waiting = false;
            } else {
                #[cfg(any(target_os = "linux", windows))]
                if self.builds_unavailable().is_none() && !self.any_build_work() {
                    self.larp_source.waiting = false;
                    self.install_source_offer(false);
                }
            }
        }
    }

    /// Asks the link's repository for its newest release for this system and card maker. A look
    /// that cannot start now (a game, a clear, an install of the same link, another look of the
    /// same link, the settings not open) is asked anew once what stops it has ended.
    pub(super) fn start_source_look(&mut self) {
        // No system but Linux can start a larp from a repository: no host is asked for one.
        if !cfg!(target_os = "linux") {
            return;
        }
        let Some(repository) = self.larp_source_repository() else {
            return;
        };
        if !self.larp_source_confirmed() {
            return;
        }
        if self.source_game_runs()
            || self.state.is_none()
            || self.source_clear_running()
            || self.source_work_underway(&repository)
        {
            self.larp_source.look_wanted = true;
            return;
        }
        let Some(target) = self.data_folder() else {
            return;
        };
        if self.larp_source.look.as_ref().is_some_and(|look| {
            look.repository == repository
                && look.target == target
                && matches!(look.state, LookState::Running(_))
        }) {
            // A look of this link still asks the repository: a check now asks it again once
            // that look has ended.
            self.larp_source.look_wanted = true;
            return;
        }
        let Ok(build) = builds::larp_build(&repository) else {
            return;
        };
        self.larp_source.looks = self.larp_source.looks.wrapping_add(1);
        let number = self.larp_source.looks;
        let cancel = Cancel::default();
        self.larp_source.look = Some(Looked {
            number,
            repository: repository.clone(),
            target: target.clone(),
            state: LookState::Running(cancel.clone()),
        });
        self.larp_source.look_wanted = false;
        #[cfg(any(target_os = "linux", windows))]
        let maker = self
            .known_card
            .as_ref()
            .and_then(crate::engine::list::CardMaker::of);
        #[cfg(not(any(target_os = "linux", windows)))]
        let maker = None;
        let sender = self.sender.clone();
        #[cfg(test)]
        let door = self.source_door.clone();
        self.spawn("larp source", move || {
            #[cfg(test)]
            let answer = match &door {
                Some(door) => builds::larp_update_with(
                    &door.pace,
                    &target,
                    &build,
                    super::SYSTEM,
                    maker,
                    &cancel,
                ),
                None => builds::larp_update(&target, &build, super::SYSTEM, maker, &cancel),
            };
            #[cfg(not(test))]
            let answer = builds::larp_update(&target, &build, super::SYSTEM, maker, &cancel);
            deliver(
                &sender,
                Message::SourceLooked(number, repository, target, answer),
            );
        });
    }

    /// Who stops a press on the link's button now: a game, a clear, another build's work or the
    /// settings not open, as the builds' own rule says.
    fn link_blocked(&self) -> Option<String> {
        #[cfg(any(target_os = "linux", windows))]
        {
            self.builds_unavailable()
                .or_else(|| self.any_build_work().then(|| words::BUILD_BUSY.to_owned()))
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            None
        }
    }

    /// Why the last press on the link's button did not start anything, while what stopped it
    /// still stands.
    pub(super) fn source_refusal_problem(&self) -> Option<String> {
        self.larp_source.refusal.clone()
    }

    /// Whether an install or removal of a repository larp for `repository` is under way.
    fn source_work_underway(&self, repository: &str) -> bool {
        #[cfg(any(target_os = "linux", windows))]
        {
            self.link_work_in_progress(repository)
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            let _ = repository;
            false
        }
    }

    /// Stops the look under way: the window closes, or the link or data folder changed.
    pub(super) fn cancel_source_look(&mut self) {
        if let Some(look) = self.larp_source.look.as_mut()
            && let LookState::Running(cancel) = &look.state
        {
            cancel.cancel();
        }
    }

    /// Ends the look under way without a trace, for a game, a clear, a link or folder change or
    /// an install of the same link; `ask_after` has the end of that ask the repository anew.
    pub(super) fn end_source_look(&mut self, ask_after: bool) {
        self.cancel_source_look();
        self.larp_source.look = None;
        if ask_after && self.larp_source_confirmed() {
            self.larp_source.look_wanted = true;
        }
    }

    /// What a look at the repository of this number and link told.
    pub(super) fn source_looked(
        &mut self,
        number: u64,
        repository: String,
        target: PathBuf,
        answer: Result<Option<Update>, LookupError>,
    ) {
        let current = self.larp_source.look.as_ref().is_some_and(|look| {
            look.number == number
                && look.repository == repository
                && look.target == target
                && matches!(look.state, LookState::Running(_))
        });
        if !current
            || self.larp_source_repository().as_deref() != Some(repository.as_str())
            || self.data_folder().as_deref() != Some(target.as_path())
        {
            return;
        }
        let name = words::larp_source_name(&repository);
        let state = match answer {
            Ok(Some(update)) => {
                self.larp_source.offer = Some((repository, target, update));
                LookState::Done
            }
            Ok(None) => {
                self.larp_source.offer = None;
                LookState::Done
            }
            Err(error) => {
                self.larp_source.offer = None;
                match words::larp_lookup_error(&error, &name) {
                    Some(sentence) => {
                        if !matches!(error, LookupError::Cancelled) {
                            self.log("the larp source look", &error);
                        }
                        LookState::Failed(sentence)
                    }
                    None => LookState::Stopped,
                }
            }
        };
        if let Some(look) = self.larp_source.look.as_mut() {
            look.state = state;
        }
        if self.source_offer_update().is_none() {
            self.larp_source.pending_take = false;
        }
    }

    pub(super) fn source_look_running(&self) -> bool {
        self.larp_source
            .look
            .as_ref()
            .is_some_and(|look| matches!(look.state, LookState::Running(_)))
    }

    /// The update the link's repository offered for the link and data folder in use.
    fn source_offer_update(&self) -> Option<&Update> {
        let repository = self.larp_source_repository()?;
        let target = self.data_folder()?;
        let (repo, folder, update) = self.larp_source.offer.as_ref()?;
        (*repo == repository && *folder == target).then_some(update)
    }

    /// The offer's update, cloned for an install on a thread of its own.
    pub(super) fn source_offer_update_cloned(&self) -> Option<Update> {
        self.source_offer_update().cloned()
    }

    /// What the larp card of the link's build offers, when the repository offered a release for
    /// the link in use.
    pub(super) fn source_card_offer(
        &self,
        build: &crate::engine::list::Build,
    ) -> Option<BuildOffer> {
        let repository = self.larp_source_repository()?;
        if build.repository != repository {
            return None;
        }
        let update = self.source_offer_update()?;
        Some(BuildOffer {
            version: update.to.clone(),
            size: update.size,
            repair: self
                .installed_build(build)
                .is_some_and(|installed| installed.damaged),
            changed: update.changed,
        })
    }

    /// The installed version of the link's larp, as the last look at the data folder found it,
    /// and whether its files are missing or changed.
    fn source_installed_version(&self, repository: &str) -> Option<(String, bool)> {
        #[cfg(any(target_os = "linux", windows))]
        {
            self.link_installed_version(repository)
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            let _ = repository;
            None
        }
    }

    /// Why a look or a download of the link's larp failed, on the source row and on its offer.
    fn source_install_problem(&self, repository: &str) -> Option<String> {
        #[cfg(any(target_os = "linux", windows))]
        {
            self.link_problem(repository)
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            let _ = repository;
            None
        }
    }

    /// Why the last look at `repository` failed, when it was the look for the data folder in use.
    pub(super) fn source_look_problem(&self, repository: &str) -> Option<String> {
        let target = self.data_folder()?;
        let look = self.larp_source.look.as_ref()?;
        if look.repository != repository || look.target != target {
            return None;
        }
        match &look.state {
            LookState::Failed(sentence) => Some(sentence.clone()),
            LookState::Running(_) | LookState::Stopped | LookState::Done => None,
        }
    }

    /// Whether the link's repository answered that the installed larp is its newest.
    pub(super) fn source_larp_current(&self) -> bool {
        let Some(repository) = self.link_for_start() else {
            return false;
        };
        self.larp_source.look.as_ref().is_some_and(|look| {
            matches!(look.state, LookState::Done)
                && look.repository == repository
                && Some(&look.target) == self.data_folder().as_ref()
        }) && self.source_offer_update().is_none()
            && self
                .source_installed_version(&repository)
                .is_some_and(|(_, damaged)| !damaged)
    }

    /// Whether the page holds a usable link, address or host of the person's: an unusable one
    /// kept from another program is not shown and counts as no change.
    fn sources_changed(&self) -> bool {
        self.more.sources.valid_larp_repository().is_some()
            || [
                SourcePart::Larp,
                SourcePart::Proton,
                SourcePart::Umu,
                SourcePart::Runtime,
                SourcePart::Sdl3,
                SourcePart::D3dCompiler,
            ]
            .into_iter()
            .any(|part| self.more.sources.valid_addresses(part).next().is_some())
            || self.more.sources.valid_hosts().next().is_some()
    }

    /// Why the Sources page cannot be changed now: the settings are not this window's, as in a
    /// second window or while a game started outside runs.
    fn source_lock(&self) -> Option<String> {
        if self.state.is_some() {
            return None;
        }
        if let Some(Unopened::DataFolder(sentence) | Unopened::Other(sentence)) =
            &self.state_problem
        {
            return Some(sentence.clone());
        }
        Some(words::FAULT.to_owned())
    }

    /// The Sources page's plain value: where larp comes from, how it stands, and every row of
    /// addresses and hosts.
    pub(super) fn sources_shown(&self) -> SourceSettings {
        let repository = self.larp_source_repository();
        let confirmed = repository.is_some() && self.larp_source_confirmed();
        let (line, look_problem) = match &repository {
            None => (words::LARP_SOURCE_OFFICIAL.to_owned(), None),
            Some(repository) => {
                #[cfg(target_os = "linux")]
                let line = if !confirmed {
                    words::LARP_SOURCE_NOT_CONFIRMED.to_owned()
                } else if let Some((version, damaged)) = self.source_installed_version(repository) {
                    if damaged {
                        words::larp_source_damaged(&version)
                    } else {
                        words::larp_source_installed(&version)
                    }
                } else if self.source_look_running() {
                    words::LARP_SOURCE_CHECKING.to_owned()
                } else {
                    words::LARP_SOURCE_NOT_DOWNLOADED.to_owned()
                };
                #[cfg(not(target_os = "linux"))]
                let line = {
                    let _ = confirmed;
                    words::LARP_SOURCE_UNSUPPORTED.to_owned()
                };
                let look_problem = self.source_look_problem(repository);
                (line, look_problem)
            }
        };
        let install_problem = repository
            .as_deref()
            .and_then(|repository| self.source_install_problem(repository));
        let refusal_problem = repository
            .as_ref()
            .and_then(|_| self.source_refusal_problem());
        let problem = look_problem.or(install_problem).or(refusal_problem);
        SourceSettings {
            repository,
            line,
            problem,
            rows: self.source_rows(),
            changed: self.sources_changed(),
            unchecked: self.link_for_start().is_some(),
            locked: self.source_lock(),
        }
    }

    /// The sentence on the Updates page's news while a look at the link's repository failed and
    /// the next start uses the link's larp.
    pub(super) fn source_lookup_news(&self) -> Option<String> {
        let repository = self.link_for_start()?;
        self.source_look_problem(&repository)
    }

    /// The installed larp of the link while the next start uses it, and whether its files are
    /// missing or changed; `None` while none is installed.
    pub(super) fn source_larp_version(&self) -> Option<(String, bool)> {
        self.source_installed_version(&self.link_for_start()?)
    }

    /// Where the larp comes from on the Updates page while the next start uses the link's larp.
    pub(super) fn source_larp_note(&self) -> Option<String> {
        let repository = self.link_for_start()?;
        Some(words::larp_source_name(&repository))
    }

    fn source_rows(&self) -> Vec<SourceRow> {
        let kinds: &[SourceKind] = match Platform::THIS {
            Platform::Linux => &[
                SourceKind::Larp,
                SourceKind::Proton,
                SourceKind::Umu,
                SourceKind::Runtime,
                SourceKind::Sdl3,
                SourceKind::D3dCompiler,
                SourceKind::Hosts,
            ],
            Platform::Windows | Platform::MacOs => &[
                SourceKind::Larp,
                SourceKind::Sdl3,
                SourceKind::D3dCompiler,
                SourceKind::Hosts,
            ],
        };
        #[cfg(any(target_os = "linux", windows))]
        let maker = self
            .known_card
            .as_ref()
            .and_then(crate::engine::list::CardMaker::of);
        #[cfg(not(any(target_os = "linux", windows)))]
        let maker = None;
        let official_of = |list: &List| -> Vec<Vec<String>> {
            kinds
                .iter()
                .map(|kind| official_addresses(list, *kind, maker))
                .collect()
        };
        let official: Vec<Vec<String>> = if let Some(updates) = &self.updates {
            updates.with_lists(|lists| official_of(lists.current()))
        } else if let Some(lists) = &self.lists {
            official_of(lists.current())
        } else {
            vec![Vec::new(); kinds.len()]
        };
        kinds
            .iter()
            .zip(official)
            .map(|(kind, official)| SourceRow {
                kind: *kind,
                name: words::source_part_name(*kind).to_owned(),
                added: match kind.part() {
                    Some(part) => self
                        .more
                        .sources
                        .valid_addresses(part)
                        .map(str::to_owned)
                        .collect(),
                    None => self.more.sources.valid_hosts().map(str::to_owned).collect(),
                },
                official,
            })
            .collect()
    }

    /// The offer of the link's larp for the Updates page and Play's notice, while the next start
    /// uses the link's larp and the repository offered a newer release or a changed file.
    pub(super) fn source_offer_shown(&self) -> Option<screen::Offer> {
        #[cfg(target_os = "linux")]
        {
            let repository = self.link_for_start()?;
            let update = self.source_offer_update()?;
            let build = builds::larp_build(&repository).ok()?;
            if !builds::larp_confirmed(&self.more, &build) {
                return None;
            }
            let work = self.link_shown_work(&build);
            let installing = matches!(work, Some(BuildWork::Starting | BuildWork::Installing(_)));
            let waits = self.larp_source.waiting && !installing;
            let notes = if installing {
                match work {
                    Some(work) => words::build_work(work),
                    None => String::new(),
                }
            } else if waits {
                String::new()
            } else {
                words::larp_source_offer_notes(update.from.as_deref(), update.changed).to_owned()
            };
            Some(screen::Offer {
                what: Offered::Larp,
                version: update.to.clone(),
                notes,
                size: update.size,
                waits,
                cancels: installing,
                source_larp: true,
                problem: self
                    .link_problem(&repository)
                    .or_else(|| self.source_refusal_problem()),
            })
        }
        #[cfg(not(target_os = "linux"))]
        {
            None
        }
    }

    /// The update offers to show: while the next start uses the link's larp, the signed list's
    /// larp is never offered and the link's own offer stands first.
    pub(super) fn source_offers(&self, offers: Vec<screen::Offer>) -> Vec<screen::Offer> {
        if self.link_for_start().is_none() {
            return offers;
        }
        let mut kept: Vec<screen::Offer> = offers
            .into_iter()
            .filter(|offer| offer.what != Offered::Larp)
            .collect();
        if let Some(offer) = self.source_offer_shown() {
            kept.insert(0, offer);
        }
        kept
    }

    /// The person pressed the button of a larp offer of the link's larp while the next start uses
    /// it. Returns whether this handled the press.
    pub(super) fn take_source_offer(&mut self, what: Offered, version: &str) -> bool {
        let _ = version;
        if what != Offered::Larp {
            return false;
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
        #[cfg(target_os = "linux")]
        {
            let Some(repository) = self.link_for_start() else {
                return false;
            };
            let Ok(build) = builds::larp_build(&repository) else {
                return true;
            };
            // Only the offer's own download is stopped here: another link's, another folder's or
            // another build's work is never cancelled by a press on this link's button.
            if matches!(
                self.link_shown_work(&build),
                Some(BuildWork::Starting | BuildWork::Installing(_))
            ) {
                self.cancel_build();
                return true;
            }
            let Some(update) = self.source_offer_update().cloned() else {
                return true;
            };
            if update.to != version {
                return true;
            }
            if self.source_game_runs() {
                self.larp_source.waiting = true;
                return true;
            }
            self.install_source_offer(false);
            true
        }
    }

    /// Starts the download of the offered larp of the link in use. `warned`: the person answered
    /// the warning for this link now.
    pub(super) fn install_source_offer(&mut self, warned: bool) {
        #[cfg(target_os = "linux")]
        {
            if self.source_game_runs() {
                self.larp_source.waiting = true;
                return;
            }
            let Some(repository) = self.larp_source_repository() else {
                return;
            };
            let Ok(build) = builds::larp_build(&repository) else {
                return;
            };
            let Some(update) = self.source_offer_update_cloned() else {
                return;
            };
            let confirmed = builds::larp_confirmed(&self.more, &build);
            if !warned && !confirmed {
                return;
            }
            if let Some(reason) = self.builds_unavailable() {
                if !self.source_game_runs() {
                    self.larp_source.refusal = Some(reason);
                }
                return;
            }
            if self.any_build_work() {
                self.larp_source.refusal = Some(words::BUILD_BUSY.to_owned());
                return;
            }
            self.larp_source.refusal = None;
            if warned && !confirmed {
                self.more.confirm_larp(&build);
                self.touched = true;
            }
            self.save();
            let Some(state) = self.state.as_mut() else {
                return;
            };
            let data = match state.judge() {
                Ok(data) => data,
                Err(error) => {
                    self.log("the data folder", &error);
                    let sentence = words::start_error(&error, self.parts.home.as_deref());
                    self.link_refuse(&build, sentence);
                    return;
                }
            };
            self.larp_source.waiting = false;
            let repository_label = build.repository.clone();
            if !self.begin_link_install(build, data, update)
                && let Ok(build) = builds::larp_build(&repository_label)
            {
                self.link_refuse(&build, words::BUILD_BUSY.to_owned());
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = warned;
        }
    }

    /// The person pressed INSTALL before the repository answered: the download starts once its
    /// look offers a release.
    pub(super) fn source_install_pending(&mut self) {
        self.larp_source.pending_take = true;
        self.larp_source.look_wanted = true;
    }

    /// Records the person's yes to the warning for the link in use.
    pub(super) fn source_confirm(&mut self, build: &crate::engine::list::Build) {
        self.more.confirm_larp(build);
        self.larp_source.confirmed = true;
        self.changed(Spot::LarpSource);
    }

    /// The download of the link's larp started: nothing waits for a look's offer any more.
    pub(super) fn source_install_cleared(&mut self) {
        self.larp_source.pending_take = false;
    }

    /// Whether a finished work of this repository and data folder belongs to the link and folder
    /// in use: anything else it found or failed at is not this context's to change.
    fn source_work_current(&self, repository: &str, target: Option<&Path>) -> bool {
        self.larp_source_repository().as_deref() == Some(repository)
            && self.data_folder().as_deref() == target
    }

    /// The download of the link's larp ended whole in the context in use: the offer is no longer
    /// needed, and the repository is asked anew after the install.
    pub(super) fn source_installed(&mut self, repository: &str, target: Option<&Path>) {
        if !self.source_work_current(repository, target) {
            return;
        }
        self.larp_source.offer = None;
        self.larp_source.look = None;
        self.larp_source.look_wanted = self.larp_source_confirmed();
    }

    /// The link's larp was removed in the context in use: ask the repository again for where its
    /// larp stands.
    pub(super) fn source_after_removal(&mut self, repository: &str, target: Option<&Path>) {
        if !self.source_work_current(repository, target) {
            return;
        }
        self.larp_source.offer = None;
        self.larp_source.look = None;
        self.larp_source.look_wanted = self.larp_source_confirmed();
    }

    /// An install of the link's larp failed or was cancelled in the context in use: the offer
    /// stays, and the repository is asked anew.
    pub(super) fn source_install_ended(&mut self, repository: &str, target: Option<&Path>) {
        if !self.source_work_current(repository, target) {
            return;
        }
        self.larp_source.look = None;
        self.larp_source.look_wanted = self.larp_source_confirmed();
    }

    /// Another Check now or daily check began: ask the link's repository too.
    pub(super) fn source_check_begun(&mut self) {
        if self.larp_source_repository().is_none() || !self.larp_source_confirmed() {
            return;
        }
        if self.source_game_runs() {
            self.larp_source.look_wanted = true;
        } else {
            self.start_source_look();
        }
    }

    /// What a person did on the Sources page, as the worker handles it. While the settings are
    /// not this window's nothing changes: the page's controls are locked, and a stray report
    /// changes nothing.
    pub(super) fn source_event(&mut self, event: Event) {
        if self.state.is_none() {
            return;
        }
        match event {
            Event::UseLarpSource(link) => self.use_larp_source(&link),
            Event::ClearLarpSource => self.clear_larp_source(),
            Event::AddSourceAddress(part, address)
                if self.more.sources.add_address(part, &address).is_ok() =>
            {
                self.changed(Spot::SourcePart(part));
            }
            Event::RemoveSourceAddress(part, address)
                if self.more.sources.remove_address(part, &address).is_some() =>
            {
                self.changed(Spot::SourcePart(part));
            }
            Event::AddSourceHost(host) if self.more.sources.add_host(&host).is_ok() => {
                self.changed(Spot::SourceHosts);
            }
            Event::RemoveSourceHost(host) if self.more.sources.remove_host(&host).is_some() => {
                self.changed(Spot::SourceHosts);
            }
            _ => {}
        }
    }

    fn use_larp_source(&mut self, link: &str) {
        let Ok(build) = builds::larp_build(link) else {
            return;
        };
        let previous = self.larp_source_repository();
        if self
            .more
            .choose_larp_source(Some(&build.repository))
            .is_err()
        {
            return;
        }
        self.more.confirm_larp(&build);
        #[cfg(any(target_os = "linux", windows))]
        {
            if let Some(previous) = &previous {
                self.link_forget(previous);
            }
            self.link_forget(&build.repository);
        }
        self.cancel_source_look();
        self.larp_source.look = None;
        self.larp_source.offer = None;
        self.larp_source.waiting = false;
        self.larp_source.pending_take = false;
        self.larp_source.refusal = None;
        self.larp_source.link = Some(build.repository.clone());
        self.larp_source.target = self.data_folder();
        self.larp_source.look_wanted = true;
        self.changed(Spot::LarpSource);
        self.source_sync();
        #[cfg(any(target_os = "linux", windows))]
        {
            self.look_at_builds();
            self.start_check();
        }
    }

    fn clear_larp_source(&mut self) {
        let previous = self.larp_source_repository();
        if self.more.choose_larp_source(None).is_err() {
            return;
        }
        #[cfg(any(target_os = "linux", windows))]
        if let Some(previous) = &previous {
            self.link_forget(previous);
        }
        self.cancel_source_look();
        self.larp_source.look = None;
        self.larp_source.offer = None;
        self.larp_source.waiting = false;
        self.larp_source.pending_take = false;
        self.larp_source.refusal = None;
        self.larp_source.look_wanted = false;
        self.larp_source.link = None;
        self.larp_source.target = self.data_folder();
        self.changed(Spot::LarpSource);
        self.source_sync();
        #[cfg(any(target_os = "linux", windows))]
        {
            self.look_at_builds();
            self.start_check();
        }
    }

    /// "Back to recommended" of Sources: clears the link, every address and every host.
    pub(super) fn reset_sources(&mut self) {
        if self.state.is_none() {
            return;
        }
        let previous = self.larp_source_repository();
        self.more.reset(SettingsPart::Sources);
        #[cfg(any(target_os = "linux", windows))]
        if let Some(previous) = &previous {
            self.link_forget(previous);
        }
        self.cancel_source_look();
        self.larp_source.look = None;
        self.larp_source.offer = None;
        self.larp_source.waiting = false;
        self.larp_source.pending_take = false;
        self.larp_source.refusal = None;
        self.larp_source.look_wanted = false;
        self.larp_source.link = None;
        self.larp_source.target = self.data_folder();
        self.changed(Spot::Recommended(Section::Sources));
        self.source_sync();
        #[cfg(any(target_os = "linux", windows))]
        {
            self.look_at_builds();
            self.start_check();
        }
    }
}

/// The official addresses of `kind` in the signed list in use, in the order they are asked.
fn official_addresses(
    list: &List,
    kind: SourceKind,
    maker: Option<crate::engine::list::CardMaker>,
) -> Vec<String> {
    let files = |component: &crate::engine::list::Component| -> Vec<String> {
        component
            .files
            .iter()
            .flat_map(|file| file.addresses.iter().cloned())
            .collect()
    };
    match kind {
        SourceKind::Larp => {
            let mut addresses: Vec<String> = Vec::new();
            if let Some(larp) =
                crate::engine::list::Larp::for_card(&list.larp, super::SYSTEM, maker)
            {
                addresses.extend(larp.file.addresses.iter().cloned());
            } else {
                for larp in list.larp.iter().filter(|larp| larp.system == super::SYSTEM) {
                    for address in &larp.file.addresses {
                        if !addresses.contains(address) {
                            addresses.push(address.clone());
                        }
                    }
                }
            }
            addresses
        }
        SourceKind::Proton => files(&list.proton),
        SourceKind::Umu => list
            .umu
            .files
            .first()
            .map_or_default(|file| file.addresses.clone()),
        SourceKind::Runtime => list
            .umu
            .files
            .get(1)
            .map_or_default(|file| file.addresses.clone()),
        SourceKind::Sdl3 => list
            .sdl3
            .files
            .first()
            .map_or_default(|file| file.addresses.clone()),
        SourceKind::D3dCompiler => list
            .d3dcompiler
            .files
            .first()
            .map_or_default(|file| file.addresses.clone()),
        SourceKind::Hosts => list.hosts.clone(),
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "../../../tests/unit/launcher/sources.rs"]
mod tests;

#[cfg(all(test, target_os = "windows"))]
mod windows_tests {
    use super::*;

    #[test]
    fn a_link_says_it_cannot_start_on_windows_yet() {
        let repository = "https://forge.example/maker/larp";
        let build = builds::larp_build(repository).expect("a repository link");
        let error = LookupError::Repository {
            detail: format!("the larp from {repository} cannot start on this system yet"),
            repository: build.repository.clone(),
        };
        assert_eq!(
            words::larp_lookup_error(&error, &words::larp_source_name(repository)).as_deref(),
            Some(words::LARP_SOURCE_UNSUPPORTED)
        );
        assert!(
            words::larp_source_warning(repository, false).contains("can't start on Windows yet"),
            "the warning says it cannot start on Windows yet"
        );
        assert!(
            words::LARP_SOURCE_UNSUPPORTED.contains("can't start on this system yet")
                && words::LARP_SOURCE_UNSUPPORTED.contains("official larp starts"),
            "the row says the repository larp cannot start here and the official larp starts"
        );
        builds::larp_update(
            std::path::Path::new("unused"),
            &build,
            super::super::SYSTEM,
            None,
            &Cancel::default(),
        )
        .unwrap_err();
    }
}
