//! The preset on Play and the rows of the Graphics page. One preset, picked in one place for one
//! computer, is what the window names, what it warns and advises about, and what Play starts with.

use crate::engine::list::List;
use crate::engine::preset::{self, Computer, Launch, Picked};
use crate::engine::state::Profile;
use crate::ui::screen::{Picture, Reason, Spot};
use crate::ui::words;

use super::{Worker, play};

impl Worker {
    /// The computer the preset is picked for: what the last check reported, with the card a check
    /// last named where this one named none.
    pub(super) fn computer(&self) -> Computer {
        let report = self.report.clone().map(|mut report| {
            if report.card.is_none() {
                report.card.clone_from(&self.known_card);
            }
            report
        });
        play::preset_computer(report.as_ref(), self.display, play::window_threads())
    }

    /// Runs `read` on the list in use, the computer, the preset that counts there and what it gives
    /// larp with the person's changes, all as the next start takes them. `None` without a list.
    pub(super) fn with_pick<T>(
        &self,
        read: impl FnOnce(&List, &Computer, Option<&Picked<'_>>, &Launch) -> T,
    ) -> Option<T> {
        let computer = self.computer();
        self.updates.as_ref().map(|updates| {
            updates.with_lists(|lists| {
                let list = lists.current();
                let (picked, launch) = play::pick_and_launch(
                    list,
                    &computer,
                    &self.more.profile,
                    &self.more.profile_switches,
                );
                read(list, &computer, picked.as_ref(), &launch)
            })
        })
    }

    /// Whether `picked` can be told yet: before the first check answers, nobody knows the card, and
    /// only the person's own choice stands.
    fn is_settled(&self, picked: &Picked<'_>) -> bool {
        self.report.is_some() || picked.reason == preset::Reason::Chosen
    }

    /// What the card lacks for `picked` with what the Proton page's own settings make of `launch`.
    fn shortage(
        &self,
        computer: &Computer,
        picked: &Picked<'_>,
        launch: &Launch,
    ) -> Option<preset::Short> {
        let launch = play::with_page_settings(launch.clone(), &self.more);
        preset::short(computer, picked.preset, &launch)
    }

    /// The presets on Play, and what to know about the one that counts.
    pub(super) fn picture_shown(&self) -> Picture {
        self.with_pick(|list, computer, picked, launch| {
            let picked = picked.filter(|picked| self.is_settled(picked))?;
            let reason = match &picked.reason {
                preset::Reason::Chosen => Reason::ChosenByPerson,
                preset::Reason::Card { name, video_memory } => Reason::PickedFor {
                    card: preset::model_name(name).to_owned(),
                    memory_gb: words::whole_gb(*video_memory),
                },
                preset::Reason::Unknown { card } => Reason::Unknown {
                    card: card
                        .as_deref()
                        .map(|card| preset::model_name(card).to_owned()),
                },
            };
            let gone = picked
                .gone
                .as_deref()
                .map(|gone| words::preset_gone(gone, &picked.preset.name));
            Some(Picture {
                profiles: list
                    .presets
                    .iter()
                    .map(|preset| preset.name.clone())
                    .collect(),
                chosen: list
                    .presets
                    .iter()
                    .position(|preset| preset.id == picked.preset.id)?,
                reason,
                line: Some(picked.preset.line.clone()),
                short: self
                    .shortage(computer, picked, launch)
                    .map(|short| words::low_memory(&short)),
                frames: preset::frames(picked.preset, computer.card.as_ref())
                    .map(|frames| words::frames(&frames)),
                advice: gone
                    .into_iter()
                    .chain(
                        picked
                            .advice
                            .iter()
                            .map(|advice| words::preset_advice(*advice)),
                    )
                    .collect(),
                computer: words::computer(computer),
            })
        })
        .flatten()
        .unwrap_or_default()
    }

    /// Keeps the preset at `index` of the list as the person's own choice.
    pub(super) fn pick_profile(&mut self, index: usize) {
        let chosen = self.updates.as_ref().and_then(|updates| {
            updates.with_lists(|lists| {
                let presets = &lists.current().presets;
                presets.get(index).map(|preset| preset.id.clone())
            })
        });
        if let Some(id) = chosen {
            self.more.profile = Profile::named(id);
            self.changed(Spot::Preset);
        }
    }

    /// The value the next start gives larp for the setting `name`, whoever wants it.
    pub(super) fn next_value(&self, name: &str) -> Option<String> {
        self.with_pick(|_, _, _, launch| {
            play::with_page_settings(launch.clone(), &self.more)
                .value(name)
                .map(str::to_owned)
        })?
    }
}
