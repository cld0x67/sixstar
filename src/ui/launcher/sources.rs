//! The download addresses and list hosts of Settings > Sources: the ordered rows the page shows,
//! and what a person adds or removes.

use crate::engine::list::List;
use crate::engine::state::{Section as SettingsPart, SourcePart};
use crate::ui::screen::{Event, Section, SourceKind, SourceRow, SourceSettings, Spot};
use crate::ui::words;

use super::{Unopened, Worker};

/// The test build's stand-in for an own build's repository server and its file downloads.
#[cfg(test)]
#[derive(Clone)]
pub(super) struct SourceDoor {
    pub(super) pace: crate::engine::builds::Pace,
    pub(super) conduct: crate::engine::fetch::Conduct,
}

impl Worker {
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

    /// Whether the page holds a usable address or host of the person's: an unusable one kept from
    /// another program is not shown and counts as no change.
    fn sources_changed(&self) -> bool {
        [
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

    /// The Sources page's plain value: every row of addresses and hosts.
    pub(super) fn sources_shown(&self) -> SourceSettings {
        SourceSettings {
            rows: self.source_rows(),
            changed: self.sources_changed(),
            locked: self.source_lock(),
        }
    }

    fn source_rows(&self) -> Vec<SourceRow> {
        let kinds = SourceKind::for_platform(self.screen.platform);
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

    /// What a person did on the Sources page, as the worker handles it. While the settings are
    /// not this window's nothing changes: the page's controls are locked, and a stray report
    /// changes nothing.
    pub(super) fn source_event(&mut self, event: Event) {
        if self.state.is_none() {
            return;
        }
        match event {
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

    /// "Back to recommended" of Sources: clears every address and every host; the own builds stay.
    pub(super) fn reset_sources(&mut self) {
        if self.state.is_none() {
            return;
        }
        self.more.reset(SettingsPart::Sources);
        self.changed(Spot::Recommended(Section::Sources));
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
