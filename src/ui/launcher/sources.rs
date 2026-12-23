//! The larp's source in Settings > Sources: its repository link, the look at that repository, the
//! update offer it gives, and the ordered download addresses and list hosts the page shows. An
//! answer for a link the person replaced changes nothing on the page.

use std::path::PathBuf;

use crate::engine::builds::{self, LookupError, Update};
use crate::engine::fetch::Cancel;
use crate::engine::list::List;
use crate::engine::state::Section as SettingsPart;
#[cfg(target_os = "linux")]
use crate::ui::screen::BuildWork;
use crate::ui::screen::{
    self, BuildOffer, Event, Offered, Platform, Section, SourceKind, SourceRow, SourceSettings,
    Spot,
};
use crate::ui::words;

use super::{Message, Worker, deliver};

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
    /// The person pressed INSTALL on the card before the repository answered: the download starts
    /// once its look offers a release.
    pending_take: bool,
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
    Done,
}

impl Worker {
    /// The valid repository link in the settings, normalized as `https://host/owner/name`.
    pub(super) fn larp_source_repository(&self) -> Option<String> {
        let link = self.more.sources.valid_larp_repository()?;
        builds::larp_build(link).ok().map(|build| build.repository)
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
            self.larp_source.link.clone_from(&link);
            self.larp_source.target.clone_from(&target);
            self.larp_source.confirmed = confirmed;
            self.larp_source.look_wanted = confirmed;
        }
        if self.source_game_runs() || self.state.is_none() {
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

    /// Asks the link's repository for its newest release for this system and card maker.
    pub(super) fn start_source_look(&mut self) {
        let Some(repository) = self.larp_source_repository() else {
            return;
        };
        if !self.larp_source_confirmed() {
            return;
        }
        if self.source_game_runs() || self.state.is_none() {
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

    /// Stops the look under way: the window closes, or the link or data folder changed.
    pub(super) fn cancel_source_look(&mut self) {
        if let Some(look) = self.larp_source.look.as_mut()
            && let LookState::Running(cancel) = &look.state
        {
            cancel.cancel();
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
            look.number == number && look.repository == repository && look.target == target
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
                    None => LookState::Done,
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

    fn source_look_running(&self) -> bool {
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
        })
    }

    /// The installed version of the link's larp, as the last look at the data folder found it.
    fn source_installed_version(&self, repository: &str) -> Option<String> {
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

    /// The Sources page's plain value: where larp comes from, how it stands, and every row of
    /// addresses and hosts.
    pub(super) fn sources_shown(&self, changed: bool) -> SourceSettings {
        let repository = self.larp_source_repository();
        let confirmed = repository.is_some() && self.larp_source_confirmed();
        let (line, look_problem) = match &repository {
            None => (words::LARP_SOURCE_OFFICIAL.to_owned(), None),
            Some(repository) => {
                let line = if !confirmed {
                    words::LARP_SOURCE_NOT_CONFIRMED.to_owned()
                } else if let Some(version) = self.source_installed_version(repository) {
                    words::larp_source_installed(&version)
                } else if self.source_look_running() {
                    words::LARP_SOURCE_CHECKING.to_owned()
                } else {
                    words::LARP_SOURCE_NOT_DOWNLOADED.to_owned()
                };
                let look_problem = self.source_lookup_news();
                (line, look_problem)
            }
        };
        let install_problem = repository
            .as_deref()
            .and_then(|repository| self.source_install_problem(repository));
        let problem = look_problem.or(install_problem);
        SourceSettings {
            repository,
            line,
            problem,
            rows: self.source_rows(),
            changed,
        }
    }

    /// The sentence on the Updates page's news while a look at the link's repository failed.
    pub(super) fn source_lookup_news(&self) -> Option<String> {
        let repository = self.larp_source_repository()?;
        let look = self.larp_source.look.as_ref()?;
        if look.repository != repository {
            return None;
        }
        match &look.state {
            LookState::Failed(sentence) => Some(sentence.clone()),
            LookState::Running(_) | LookState::Done => None,
        }
    }

    /// The larp's version on the Updates page while a link is set: the installed one, or that it
    /// is not installed.
    pub(super) fn source_larp_version(&self) -> Option<String> {
        let repository = self.larp_source_repository()?;
        Some(
            self.source_installed_version(&repository)
                .unwrap_or_else(|| words::NOT_INSTALLED.to_owned()),
        )
    }

    /// Where the larp comes from on the Updates page while a link is set.
    pub(super) fn source_larp_note(&self) -> Option<String> {
        let repository = self.larp_source_repository()?;
        Some(words::updates_larp_source(&repository))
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
                    Some(part) => self.more.sources.addresses(part).to_vec(),
                    None => self.more.sources.hosts().to_vec(),
                },
                official,
            })
            .collect()
    }

    /// The offer of the link's larp for the Updates page and Play's notice, while the link is set
    /// and the repository offered a newer release or a changed file.
    pub(super) fn source_offer_shown(&self) -> Option<screen::Offer> {
        #[cfg(target_os = "linux")]
        {
            let repository = self.larp_source_repository()?;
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
                words::larp_source_offer_notes(update.from.as_deref(), update.changed)
            };
            Some(screen::Offer {
                what: Offered::Larp,
                version: update.to.clone(),
                sentence: words::larp_source_offer(
                    &words::larp_source_name(&repository),
                    &update.to,
                    update.from.as_deref(),
                    update.changed,
                ),
                notes,
                size: update.size,
                waits,
                cancels: installing,
                source_larp: true,
                problem: self.link_problem(&repository),
            })
        }
        #[cfg(not(target_os = "linux"))]
        {
            None
        }
    }

    /// The update offers to show: while a link is set, the signed list's larp is never offered and
    /// the link's own offer stands first.
    pub(super) fn source_offers(&self, offers: Vec<screen::Offer>) -> Vec<screen::Offer> {
        if self.larp_source_repository().is_none() {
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

    /// The person pressed the button of a larp offer while a link is set. Returns whether this
    /// handled the press.
    pub(super) fn take_source_offer(&mut self, what: Offered, version: &str) -> bool {
        if what != Offered::Larp || self.larp_source_repository().is_none() {
            return false;
        }
        #[cfg(target_os = "linux")]
        {
            if self.link_work_underway() {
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
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = version;
        }
        true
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
                    self.link_refuse(&build, reason);
                }
                return;
            }
            if self.any_build_work() {
                self.link_refuse(&build, words::BUILD_BUSY.to_owned());
                return;
            }
            if warned && !confirmed {
                self.more.confirm_larp(&build);
                self.touched = true;
                self.save();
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

    /// The download of the link's larp ended whole: the offer is no longer needed.
    pub(super) fn source_installed(&mut self, repository: &str) {
        if self
            .larp_source
            .offer
            .as_ref()
            .is_some_and(|(repo, ..)| repo == repository)
        {
            self.larp_source.offer = None;
        }
        if let Some(look) = self.larp_source.look.as_mut()
            && look.repository == repository
        {
            look.state = LookState::Done;
        }
    }

    /// The link's larp was removed: ask the repository again for where its larp stands.
    pub(super) fn source_after_removal(&mut self, repository: &str) {
        if self
            .larp_source
            .offer
            .as_ref()
            .is_some_and(|(repo, ..)| repo == repository)
        {
            self.larp_source.offer = None;
        }
        if self.larp_source_repository().as_deref() == Some(repository) {
            self.larp_source.look_wanted = true;
        }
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

    /// What a person did on the Sources page, as the worker handles it.
    pub(super) fn source_event(&mut self, event: Event) {
        match event {
            Event::UseLarpSource(link) => self.use_larp_source(&link),
            Event::ClearLarpSource => self.clear_larp_source(),
            Event::AddSourceAddress(part, address)
                if self.more.sources.add_address(part, &address).is_ok() =>
            {
                self.changed(Spot::SourcePart(part));
            }
            Event::RemoveSourceAddress(part, index)
                if self.more.sources.remove_address(part, index).is_some() =>
            {
                self.changed(Spot::SourcePart(part));
            }
            Event::AddSourceHost(host) if self.more.sources.add_host(&host).is_ok() => {
                self.changed(Spot::SourceHosts);
            }
            Event::RemoveSourceHost(index) if self.more.sources.remove_host(index).is_some() => {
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
            words::larp_source_warning(repository).contains("can't start on Windows yet"),
            "the warning says it cannot start on Windows yet"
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
