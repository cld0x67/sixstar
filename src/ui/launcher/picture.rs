//! The preset on Play and its settings under Advanced. One preset, picked in one place for one
//! computer, is what the window names, what it warns and advises about, and what Play starts with.

use std::collections::BTreeMap;

use crate::engine::list::{self, List, Values};
use crate::engine::preset::{self, By, Computer, Launch, Picked};
use crate::engine::state::Profile;
use crate::ui::screen::{Picture, ProfileSetting, Reason, Source, Spot};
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

    /// The line for a card with less video memory than the preset needs at the size the game is
    /// started with: the preset the person chose, else the one picked as Play picks it. It advises
    /// and stops nothing, and says nothing where the card's memory is unknown.
    pub(super) fn short_memory(&self) -> Option<String> {
        self.report.as_ref()?;
        self.with_pick(|_, computer, picked, launch| {
            let picked = picked?;
            let short = self.shortage(computer, picked, launch)?;
            Some(words::short(picked, &short))
        })?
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

    /// The settings larp starts with, in the preset's order, then the person's own additions and
    /// their changes that this launcher's table does not take. The names the Proton page's switches
    /// decide are that page's alone.
    pub(super) fn profile_settings(&self) -> Vec<ProfileSetting> {
        self.with_pick(|_, computer, picked, launch| {
            if picked.is_some_and(|picked| !self.is_settled(picked)) {
                return Vec::new();
            }
            let recommended = without_changes(computer, picked);
            let used = launch
                .settings
                .iter()
                .filter(|applied| !applied.setting.switch_decided())
                .map(|applied| {
                    let (name, value) = (applied.setting.name(), applied.setting.value());
                    let choices = choices(
                        applied.setting.allowed().values,
                        value,
                        recommended.value(name),
                    );
                    ProfileSetting {
                        name: name.to_owned(),
                        chosen: choices
                            .iter()
                            .position(|choice| choice == value)
                            .unwrap_or(0),
                        choices,
                        source: match applied.by {
                            By::Preset(list::Source::Larp) => Source::Larp,
                            By::Preset(list::Source::Measured) => Source::Measured,
                            By::Person => Source::Person,
                        },
                        problem: None,
                    }
                });
            let left_out = launch.unusable.iter().map(|change| ProfileSetting {
                name: change.name.clone(),
                choices: self
                    .more
                    .profile_switches
                    .get(&change.name)
                    .cloned()
                    .into_iter()
                    .collect(),
                chosen: 0,
                source: Source::Person,
                problem: Some(words::unusable_change(&change.name)),
            });
            used.chain(left_out).collect()
        })
        .unwrap_or_default()
    }

    /// Takes the choice at `choice` for the setting at `index` of [`Self::profile_settings`]. The
    /// preset's own value takes the person's change away.
    pub(super) fn pick_profile_setting(&mut self, index: usize, choice: usize) {
        let rows = self.profile_settings();
        let Some(row) = rows.get(index).filter(|row| row.problem.is_none()) else {
            return;
        };
        let Some(value) = row.choices.get(choice) else {
            return;
        };
        let is_recommended = self
            .with_pick(|_, computer, picked, _| {
                without_changes(computer, picked).value(&row.name) == Some(value.as_str())
            })
            .unwrap_or(false);
        if is_recommended {
            self.more.profile_switches.remove(&row.name);
        } else {
            self.more
                .profile_switches
                .insert(row.name.clone(), value.clone());
        }
        self.changed(Spot::ProfileSetting(index));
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

/// What the preset alone gives larp on this computer.
fn without_changes(computer: &Computer, picked: Option<&Picked<'_>>) -> Launch {
    Launch::new(
        picked.map(|picked| picked.preset),
        computer,
        &BTreeMap::new(),
    )
}

/// The values to pick from: every one the table lists, or, where it takes any number or word, the
/// preset's own and the one in use.
fn choices(values: Values, used: &str, recommended: Option<&str>) -> Vec<String> {
    match values {
        Values::OneOf(values) => values.iter().map(|&value| value.to_owned()).collect(),
        Values::Whole { .. } | Values::Pathless => recommended
            .into_iter()
            .chain((recommended != Some(used)).then_some(used))
            .map(str::to_owned)
            .collect(),
    }
}
