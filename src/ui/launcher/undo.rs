//! Putting one changed Graphics row back to the chosen preset's value, and no other row.

use crate::ui::screen::{GraphicsKind, Spot};

use super::Worker;

impl Worker {
    /// Removes the person's single change to the Graphics option `name`, so its row holds the
    /// chosen preset's value again and every other row stays as it is. A name that holds no single
    /// change changes nothing.
    pub(super) fn undo_graphics(&mut self, name: &str) {
        if self.state.is_none() || self.more.profile_switches.remove(name).is_none() {
            return;
        }
        self.more.decided(name);
        // The same road as a change made with a control: the settings are saved and the row that
        // could not be saved says so beside itself. A row whose change was the whole row (a name
        // the table does not know) leaves no row beside the card, so the card itself says it.
        let rows = self.graphics_shown().rows;
        let spot = rows
            .iter()
            .position(|row| row.kind == GraphicsKind::Option && row.name == name)
            .map_or(Spot::Preset, Spot::Graphics);
        self.changed(spot);
    }
}
