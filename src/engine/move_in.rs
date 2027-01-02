//! Bringing over what a person already has from another port: the look at the places where other
//! launchers keep their files, the list of what can come over, and the copy into SixStar.

mod copy;
mod places;
mod sources;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::mods::Store;
use super::state::Settings;

pub(crate) use copy::clear_work;
pub use copy::{Failure, ModResult, Outcome, SaveResult, SaveState, SettingsResult, bring_over};
pub use places::{Homes, Place, Program};
pub use sources::{GameRow, Gray, ModRow, SaveRow, SettingsRow};

/// A place BRING OVER took something from, kept in the settings for the clean-up.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Kept {
    /// The place's name as the list wrote it.
    pub name: String,
    pub program: Program,
    /// The resolved data folder it was read from.
    #[serde(with = "crate::engine::state::path_bytes")]
    pub data: PathBuf,
    /// The port folder, when the person unpacked one or a settings file named it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "crate::engine::state::optional_path_bytes"
    )]
    pub port: Option<PathBuf>,
}

/// What the look found: the places and one row for each thing that can be brought over.
#[derive(Debug, Clone)]
pub struct List {
    pub places: Vec<Place>,
    /// The game folder row, only while SixStar has none.
    pub game: Option<GameRow>,
    /// The saves, newest first.
    pub saves: Vec<SaveRow>,
    pub settings: Option<SettingsRow>,
    /// The mods, in the order of their names.
    pub mods: Vec<ModRow>,
    /// Files left out of the mods folders.
    pub left_out: usize,
    /// Whether the look ended at its deadline with what it had by then; a save of such a look is
    /// never put into play by itself.
    pub cut: bool,
}

impl List {
    /// Whether nothing was found at all.
    pub fn is_empty(&self) -> bool {
        self.game.is_none()
            && self.saves.is_empty()
            && self.settings.is_none()
            && self.mods.is_empty()
    }

    /// Whether BRING OVER can run: SixStar knows the game, or a place names its folder.
    pub fn can_bring_over(&self, settings: &Settings) -> bool {
        (settings.game_folder.is_some() && settings.game_exe.is_some()) || self.game.is_some()
    }

    /// Whether the one warning before the mods stands: any mod is checked.
    pub fn warning(&self) -> bool {
        self.mods.iter().any(|row| row.checked)
    }

    /// The places that hold anything that can be taken, in order: the one with the newest save
    /// first, then the rest. The card names the first and counts the others.
    pub fn holding(&self) -> Vec<usize> {
        let mut places = Vec::new();
        let push = |place: usize, places: &mut Vec<usize>| {
            if !places.contains(&place) {
                places.push(place);
            }
        };
        for row in self.saves.iter().filter(|row| row.gray.is_none()) {
            push(row.place, &mut places);
        }
        for row in self.mods.iter().filter(|row| row.gray.is_none()) {
            push(row.place, &mut places);
        }
        if let Some(row) = &self.settings
            && let Some(place) = row.place
        {
            push(place, &mut places);
        }
        if let Some(row) = &self.game {
            push(row.place, &mut places);
        }
        places
    }
}

/// How long the look may take: places first, the mods after them, and what came by then stays.
const LOOK_TIME: Duration = Duration::from_secs(3);

/// Looks at the fixed places of the table, the folders its settings files point to, Downloads,
/// Desktop, Documents and the folders beside the game's folder.
pub fn look(homes: &Homes, settings: &Settings) -> List {
    look_with(homes, settings, &[])
}

/// As [`look`], with folders the person picked through "Choose a folder" looked at too.
pub fn look_with(homes: &Homes, settings: &Settings, picked: &[PathBuf]) -> List {
    look_until(homes, settings, picked, Instant::now() + LOOK_TIME)
}

/// As [`look_with`], ending at `deadline` with what it has by then.
pub(crate) fn look_until(
    homes: &Homes,
    settings: &Settings,
    picked: &[PathBuf],
    deadline: Instant,
) -> List {
    let (found, named) = places::find_places(homes, settings, picked, deadline);
    let data = settings
        .data_folder
        .clone()
        .unwrap_or_else(|| homes.sixstar()[0].clone());
    let store = Store::read(&data).unwrap_or_default();
    sources::build(found, &named, settings, &store, deadline)
}

/// NO THANKS answers the offer for good.
pub fn no_thanks(settings: &mut Settings) {
    settings.move_in_done = true;
}
