//! The preset on Play and the rows of the Graphics page. One preset, picked in one place for one
//! computer, is what the window names, what it warns and advises about, and what Play starts with.

use crate::engine::list::{ALLOWED, Brought, List, Overrides, Rules, Setting};
use crate::engine::preset::{self, Chosen, Computer, Launch, Picked};
use crate::engine::state::Settings;
use crate::engine::update::Updates;
use crate::ui::screen::{Picture, Reason, Recommended, Spot};
use crate::ui::words;

use super::{Worker, play};

/// What the next start with `settings` gives larp on `computer`, from the list `updates` has in use.
pub(super) fn launch_of(
    updates: Option<&Updates>,
    computer: &Computer,
    settings: &Settings,
) -> Launch {
    match updates {
        Some(updates) => updates
            .with_lists(|lists| preset::for_start(Some(lists.current()), computer, settings).1),
        None => preset::for_start(None, computer, settings).1,
    }
}

/// The preset the list recommends for the computer's card, whichever one the person chose; `None`
/// where the card or its memory is unknown.
fn recommended(list: &List, computer: &Computer) -> Option<Recommended> {
    let picked = preset::pick(list, computer, None)?;
    let preset::Reason::Card { name, video_memory } = &picked.reason else {
        return None;
    };
    Some(Recommended {
        profile: list
            .presets
            .iter()
            .position(|preset| preset.id == picked.preset.id)?,
        card: preset::model_name(name).to_owned(),
        memory_gb: words::whole_gb(*video_memory),
    })
}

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
        read: impl FnOnce(&List, &Computer, Option<&Chosen<'_>>, &Launch) -> T,
    ) -> Option<T> {
        let computer = self.computer();
        self.updates.as_ref().map(|updates| {
            updates.with_lists(|lists| {
                let list = lists.current();
                let (chosen, launch) = preset::for_start(Some(list), &computer, &self.more);
                read(list, &computer, chosen.as_ref(), &launch)
            })
        })
    }

    /// Whether `chosen` can be told yet: before the first check answers, nobody knows the card,
    /// and only the person's own choice stands.
    pub(super) fn is_settled(&self, chosen: &Chosen<'_>) -> bool {
        match chosen {
            Chosen::Own(_) => true,
            Chosen::Listed(picked) => {
                self.report.is_some() || picked.reason == preset::Reason::Chosen
            }
        }
    }

    /// What the next start gives larp for the preset that counts on `computer`, with the person's
    /// changes: the same launch Play starts and the page shows.
    pub(super) fn effective_launch(&self, computer: &Computer) -> Launch {
        launch_of(self.updates.as_deref(), computer, &self.more)
    }

    /// The settings of [`Self::effective_launch`] in table order.
    pub(super) fn effective_preset(&self, computer: &Computer) -> Vec<Setting> {
        self.effective_launch(computer)
            .settings
            .into_iter()
            .map(|applied| applied.setting)
            .collect()
    }

    /// What the card lacks for `picked` with the values larp is really started with: the preset
    /// and the person's changes, an open change's value as the game's file holds it (the start
    /// leaves those lines and gives larp no variable for them), and the Proton page's own settings
    /// over both.
    fn shortage(
        &self,
        computer: &Computer,
        picked: &Picked<'_>,
        launch: &Launch,
        build: Option<&(String, Rules)>,
    ) -> Option<preset::Short> {
        let mut launch = launch.clone();
        let overrides = Overrides::of(&self.more);
        for change in &self.changes.known {
            match overrides.setting(change.name, &change.file, None) {
                Ok(setting) => {
                    let applied = preset::Applied {
                        setting,
                        by: preset::By::Person,
                    };
                    match launch
                        .settings
                        .iter_mut()
                        .find(|set| set.setting.name() == change.name)
                    {
                        Some(set) => *set = applied,
                        None => launch.settings.push(applied),
                    }
                }
                Err(_) => launch
                    .settings
                    .retain(|set| set.setting.name() != change.name),
            }
        }
        let mut launch = play::with_page_settings(launch, &self.more);
        if let Some((_, rules)) = build {
            let typed = crate::engine::launch::typed_rows(&self.more)
                .any(|setting| setting.name() == "LARP_RESOLUTION");
            if !typed
                && let Some(allowed) = ALLOWED
                    .iter()
                    .find(|allowed| allowed.name == "LARP_RESOLUTION")
            {
                let value = launch.value("LARP_RESOLUTION").map(str::to_owned);
                let gotten = match rules.brought(allowed, value.as_deref()) {
                    Brought::File(value) | Brought::Variable(value) | Brought::Argument(value) => {
                        Some(value)
                    }
                    Brought::Untouched | Brought::Nothing | Brought::Default => None,
                };
                launch
                    .settings
                    .retain(|set| set.setting.name() != "LARP_RESOLUTION");
                if let Some(value) = gotten
                    && let Ok(setting) =
                        Overrides::of(&self.more).setting("LARP_RESOLUTION", &value, None)
                {
                    launch.settings.push(preset::Applied {
                        setting,
                        by: preset::By::Person,
                    });
                }
            }
        }
        preset::short(computer, picked.preset, &launch)
    }

    /// The name and the rows and swaps of the build the person chose, as its list entry or its
    /// installed record gives them.
    pub(super) fn chosen_build(&self) -> Option<(String, Rules)> {
        let data = self.data_folder()?;
        crate::engine::builds::chosen_rules(self.updates.as_deref(), &data, &self.more)
    }

    /// The presets on Play, and what to know about the one that counts.
    pub(super) fn picture_shown(&self) -> Picture {
        let build = self.chosen_build();
        self.with_pick(|list, computer, chosen, launch| {
            let chosen = chosen.filter(|chosen| self.is_settled(chosen))?;
            let mut profiles: Vec<String> = list
                .presets
                .iter()
                .map(|preset| preset.name.clone())
                .collect();
            let mut own = vec![false; profiles.len()];
            profiles.extend(
                self.more
                    .own_presets
                    .iter()
                    .map(|preset| preset.name.clone()),
            );
            own.extend(std::iter::repeat_n(true, self.more.own_presets.len()));
            let (chosen_index, reason, line, short, frames, advice) = match chosen {
                Chosen::Listed(picked) => {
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
                    let gone = picked.gone.as_deref().map(|gone| {
                        if self.more.profile.own_name() == Some(gone) {
                            words::own_preset_gone(gone, &picked.preset.name)
                        } else {
                            words::preset_gone(gone, &picked.preset.name)
                        }
                    });
                    let index = list
                        .presets
                        .iter()
                        .position(|preset| preset.id == picked.preset.id)?;
                    (
                        index,
                        reason,
                        Some(picked.preset.line.clone()),
                        self.shortage(computer, picked, launch, build.as_ref())
                            .map(|short| words::low_memory(&short)),
                        preset::frames(picked.preset, computer.card.as_ref())
                            .map(|frames| words::frames(&frames)),
                        gone.into_iter()
                            .chain(
                                picked
                                    .advice
                                    .iter()
                                    .map(|advice| words::preset_advice(*advice)),
                            )
                            .collect(),
                    )
                }
                Chosen::Own(picked) => {
                    let index = list.presets.len()
                        + self
                            .more
                            .own_presets
                            .iter()
                            .position(|preset| preset.name == picked.preset.name)?;
                    (
                        index,
                        Reason::ChosenByPerson,
                        None,
                        None,
                        None,
                        picked
                            .advice
                            .iter()
                            .map(|advice| words::preset_advice(*advice))
                            .collect(),
                    )
                }
            };
            Some(Picture {
                profiles,
                own,
                chosen: chosen_index,
                reason,
                recommended: recommended(list, computer),
                line,
                lines: list
                    .presets
                    .iter()
                    .map(|preset| preset.line.clone())
                    .collect(),
                short,
                frames,
                advice,
            })
        })
        .flatten()
        .unwrap_or_default()
    }

    /// Keeps the preset at `index` of the list, or the person's own preset after the list's, as
    /// the person's choice.
    pub(super) fn pick_profile(&mut self, index: usize) {
        let choice = self.updates.as_ref().and_then(|updates| {
            updates.with_lists(|lists| {
                let list = lists.current();
                if let Some(preset) = list.presets.get(index) {
                    Some(preset::PresetChoice::Listed(preset.id.clone()))
                } else {
                    let own = self.more.own_presets.get(index - list.presets.len())?;
                    Some(preset::PresetChoice::Own(own.name.clone()))
                }
            })
        });
        let Some(choice) = choice else {
            return;
        };
        let Some(updates) = self.updates.clone() else {
            return;
        };
        let chosen = updates
            .with_lists(|lists| preset::choose(&mut self.more, lists.current(), choice).is_ok());
        if chosen {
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
