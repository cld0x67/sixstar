//! `game\mods-windows` in the data folder, where the game loads mods and may write.

use std::path::Path;

use super::{Error, Tools};

/// Brings `game\mods-windows` in line with the enabled mods, and with the `mods` folders of the
/// release at `root`, whose program is `executable`, when a mod of the Mods page is on. It does
/// nothing yet: no mod is loaded from there.
#[expect(
    clippy::unnecessary_wraps,
    reason = "bringing the folder in line can fail"
)]
pub(crate) fn sync(
    _tools: &Tools,
    _root: &Path,
    _executable: &Path,
    _any_on: bool,
) -> Result<(), Error> {
    Ok(())
}
