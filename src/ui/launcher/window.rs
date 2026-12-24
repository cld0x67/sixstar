//! What the window rows keep across two steps: the saved paths a refused pick leaves, the click
//! on Play that waits for the saves, and the typed path a closing window keeps.

use std::path::PathBuf;

use crate::ui::screen::{Origin, Slot, Stage, Which};

use super::Worker;
#[cfg(any(target_os = "linux", windows))]
use super::play;

impl Worker {
    /// The path the settings name for `which`, which a refused pick leaves what Play uses.
    pub(super) fn saved_path(&self, which: Which) -> Option<PathBuf> {
        let settings = self.state.as_ref()?.settings();
        match which {
            Which::Folder => settings.game_folder.clone(),
            Which::Exe => settings.game_exe.clone(),
        }
    }

    /// Play pressed: when only the read of the saves stands in its way, the click is kept and
    /// starts the game once they are read.
    #[cfg(any(target_os = "linux", windows))]
    pub(super) fn press_play(&mut self) {
        if self.saves.reading
            && self.job.is_none()
            && crate::ui::view::missing_file(&self.screen).is_none()
            && matches!(
                self.stage_before_play(),
                Some(Stage::Checking | Stage::CheckingSaves)
            )
        {
            self.play_kept = self.play_choice();
            return;
        }
        self.begin(play::Kind::Game);
    }

    /// Starts the game for a click kept over the read of the saves once they are read, unless
    /// what it was for changed, a question stands, or the window is closing.
    #[cfg(any(target_os = "linux", windows))]
    pub(super) fn go_on_with_play(&mut self) {
        if self.play_kept.is_none() || self.saves.reading {
            return;
        }
        let Some(choice) = self.play_kept.take() else {
            return;
        };
        if self.screen.close || self.job.is_some() || self.play_choice() != Some(choice) {
            return;
        }
        // A question over Play takes the click instead of starting the game behind it.
        if self.question_stands() {
            return;
        }
        if self.ready_to_begin(play::Kind::Game).is_none() {
            self.begin(play::Kind::Game);
        }
    }

    /// macOS starts no game, so no click waits for the saves there.
    #[cfg(not(any(target_os = "linux", windows)))]
    #[expect(clippy::unused_self, reason = "macOS starts no game")]
    pub(super) fn go_on_with_play(&mut self) {}

    /// Another folder or build was picked, the window closes or a question opens: a kept click
    /// on Play is no longer the one the person made.
    #[cfg(any(target_os = "linux", windows))]
    pub(super) fn forget_kept_play(&mut self) {
        self.play_kept = None;
    }

    #[cfg(not(any(target_os = "linux", windows)))]
    #[expect(
        clippy::unused_self,
        reason = "macOS starts no game and keeps no click"
    )]
    pub(super) fn forget_kept_play(&mut self) {}

    /// The window closed while a search from a path the person picked still ran after the wait:
    /// the path stays in the settings alone, since what belongs beside it is not known, and the
    /// other slot keeps its path only when the person picked it for this game too.
    pub(super) fn keep_typed_search(&mut self) {
        let (which, path, other_stays) = if let Slot::Searching { path, .. } =
            self.screen.folder.beneath()
            && self.picked[0]
        {
            (
                Which::Folder,
                path.clone(),
                self.picked[1] && !self.paired[1],
            )
        } else if let Slot::Searching { path, .. } = self.screen.exe.beneath()
            && self.picked[1]
        {
            (Which::Exe, path.clone(), self.picked[0] && !self.paired[0])
        } else {
            return;
        };
        match which {
            Which::Folder => {
                self.screen.folder = Slot::Filled {
                    path,
                    origin: Origin::Chosen,
                };
                if !other_stays {
                    self.screen.exe = Slot::Empty;
                }
            }
            Which::Exe => {
                self.screen.exe = Slot::Filled {
                    path,
                    origin: Origin::Chosen,
                };
                if !other_stays {
                    self.screen.folder = Slot::Empty;
                }
            }
        }
        self.cancel = None;
        self.save();
    }
}
