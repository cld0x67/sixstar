//! What the window rows keep across two steps: the saved paths a refused pick leaves, the click
//! on Play that waits for the saves, the check, the folders' judgement and the look at larp's
//! files, and the typed path a closing window keeps.

use std::path::PathBuf;

#[cfg(any(target_os = "linux", windows))]
use crate::ui::screen::Stage;
use crate::ui::screen::{Origin, Slot, Which};

use super::Worker;
#[cfg(any(target_os = "linux", windows))]
use super::play;

impl Worker {
    /// The path the settings name for `which`, which a refused pick leaves what Play uses: what
    /// the open state holds, or what the file said while the state is not open yet.
    pub(super) fn saved_path(&self, which: Which) -> Option<PathBuf> {
        let settings = match &self.state {
            Some(state) => state.settings(),
            None => &self.on_file,
        };
        match which {
            Which::Folder => settings.game_folder.clone(),
            Which::Exe => settings.game_exe.clone(),
        }
    }

    /// Puts a refusal in `which`: the picked path and its sentence stand in the slot, while the
    /// saved path stays what Play uses. A refusal changes no saved half, and leaves the other slot
    /// as it was unless a search found its path from the slot replaced.
    pub(super) fn refuse_saving_the_pair(&mut self, which: Which, path: PathBuf, sentence: String) {
        let kept = self.saved_path(which);
        let has_kept = kept.is_some();
        let refused = Slot::Refused {
            path: Some(path),
            sentence,
            kept,
        };
        self.put(which, refused);
        self.forget_found(super::other(which));
        if has_kept {
            let slot = match which {
                Which::Folder => 0,
                Which::Exe => 1,
            };
            *self.person_picked(which) = self.picked_before[slot];
            *self.of_a_pair(which) = false;
            if *self.person_picked(which) {
                self.note_pair();
            }
        } else {
            *self.person_picked(which) = false;
            *self.of_a_pair(which) = false;
        }
    }

    /// Whether the slot `which` keeps what it holds when the other slot's pick brought nothing
    /// for it, or the window closed while that pick still searched: a folder the person chose or
    /// the settings saved can go with any exe, and a path picked by hand that is not yet one
    /// game's stays with it; what a search found goes with the pick it came from.
    pub(super) fn stays_beside_a_pick(&self, which: Which) -> bool {
        let (slot, picked, paired) = match which {
            Which::Folder => (&self.screen.folder, self.picked[0], self.paired[0]),
            Which::Exe => (&self.screen.exe, self.picked[1], self.paired[1]),
        };
        let slot = slot.beneath();
        let folder_stays = matches!(which, Which::Folder) && picked && slot.path().is_some();
        let holds = slot.path().is_some() || matches!(slot, Slot::Several { .. });
        folder_stays || (holds && picked && !paired)
    }

    /// Play pressed: when something Play itself waits for stands in its way, the click is kept
    /// and starts the game once every wait has answered. A look at files that were just moved has
    /// Play's own wait that begins the game when it answers.
    #[cfg(any(target_os = "linux", windows))]
    pub(super) fn press_play(&mut self) {
        if self.choosing {
            return;
        }
        if self.question_stands() {
            self.forget_kept_play();
            return;
        }
        let waits = self.play_waiting();
        let other_wait = self.saves.reading
            || matches!(
                self.stage_before_play(),
                Some(Stage::Checking | Stage::CheckingSaves)
            );
        if self.job.is_none()
            && crate::ui::view::missing_file(&self.screen).is_none()
            && waits
            && (other_wait || !self.changes.moved_waiting())
            && let Some(choice) = self.play_choice()
        {
            self.play_kept = Some(choice);
            return;
        }
        self.begin(play::Kind::Game);
    }

    /// Whether Play now waits for something still under way, rather than starting or finding a
    /// refusal: the system check, the folders' judgement, the saves read or the look at larp's
    /// files. What Play itself refers to as a wait is the one Play's button asks.
    #[cfg(any(target_os = "linux", windows))]
    fn play_waiting(&self) -> bool {
        match self.stage_before_play() {
            Some(Stage::Blocked(_)) => false,
            Some(Stage::Checking | Stage::CheckingSaves) => true,
            _ => self.changes.look_pending(),
        }
    }

    /// Starts the game for a click kept over the waits Play would have waited for, once every one
    /// of them answered, unless what it was for changed, a question or chooser opened, or the
    /// window is closing. A wait that ended in a refusal drops the click, and the line beside Play
    /// says why.
    #[cfg(any(target_os = "linux", windows))]
    pub(super) fn go_on_with_play(&mut self) {
        let Some(choice) = self.play_kept.as_ref() else {
            return;
        };
        if self.screen.close
            || self.job.is_some()
            || self.choosing
            || self.question_stands()
            || self.play_choice().as_ref() != Some(choice)
        {
            self.forget_kept_play();
            return;
        }
        if self.play_waiting() {
            return;
        }
        self.play_kept = None;
        if self.ready_to_begin(play::Kind::Game).is_none() {
            self.begin(play::Kind::Game);
        }
    }

    /// macOS starts no game, so no click waits for the saves there.
    #[cfg(not(any(target_os = "linux", windows)))]
    #[expect(clippy::unused_self, reason = "macOS starts no game")]
    pub(super) fn go_on_with_play(&mut self) {}

    /// Another folder or build was picked, a chooser or question opened, or the window closes: a
    /// kept click on Play is no longer the one the person made.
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
    /// the path stays in the settings, and what belongs beside it stays by the one rule of
    /// [`Self::stays_beside_a_pick`].
    pub(super) fn keep_typed_search(&mut self) {
        let (which, path) = if let Slot::Searching { path, .. } = self.screen.folder.beneath()
            && self.picked[0]
        {
            (Which::Folder, path.clone())
        } else if let Slot::Searching { path, .. } = self.screen.exe.beneath()
            && self.picked[1]
        {
            (Which::Exe, path.clone())
        } else {
            return;
        };
        let other_stays = self.stays_beside_a_pick(super::other(which));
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
