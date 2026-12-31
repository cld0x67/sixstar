//! What the window rows keep across two steps: the game that stays until a pick is found good, the
//! click on Play that waits for the saves, the check, the folders' judgement and the look at larp's
//! files, and the typed path a closing window keeps.

use std::path::{Path, PathBuf};

use crate::engine::find;
use crate::engine::state::Settings;
#[cfg(any(target_os = "linux", windows))]
use crate::ui::screen::{Choice, Stage};
use crate::ui::screen::{Origin, Slot, Which};

use super::Worker;
#[cfg(any(target_os = "linux", windows))]
use super::play;

/// One half of the game, its folder or its exe. A refusal, a search that still runs and a list of
/// several games leave `path` and `by_hand`: a pick changes them once it was found good, or when
/// the window closes over its search.
#[derive(Default)]
pub(super) struct Half {
    /// What the settings get, and what a refused slot goes on playing.
    path: Option<PathBuf>,
    /// The person picked it or the settings held it, instead of a search from the other half.
    by_hand: bool,
    /// The slot holds a newer pick of the person's own that is not part of the game yet: its
    /// search runs or was cut off, or it stands beside a list of several games.
    pub(super) open: bool,
    /// An exe of the person's own that was found good and waits for the folder beside it, a list
    /// of several games or one searched from again: a refused exe leaves it in its slot.
    pub(super) waiting: Option<PathBuf>,
}

impl Half {
    /// A half that a search found for the pick in the other slot, or found none for.
    pub(super) fn found(path: Option<&Path>) -> Self {
        Self {
            path: path.map(Path::to_path_buf),
            ..Self::default()
        }
    }
}

impl Worker {
    pub(super) fn half(&self, which: Which) -> &Half {
        let [folder, exe] = &self.halves;
        match which {
            Which::Folder => folder,
            Which::Exe => exe,
        }
    }

    pub(super) fn half_mut(&mut self, which: Which) -> &mut Half {
        let [folder, exe] = &mut self.halves;
        match which {
            Which::Folder => folder,
            Which::Exe => exe,
        }
    }

    /// What the slot holds, whether a box to type in stands over it or not.
    fn beneath(&self, which: Which) -> &Slot {
        match which {
            Which::Folder => self.screen.folder.beneath(),
            Which::Exe => self.screen.exe.beneath(),
        }
    }

    /// Puts the game into `settings`.
    pub(super) fn keep_game(&self, settings: &mut Settings) {
        let [folder, exe] = &self.halves;
        settings.game_folder.clone_from(&folder.path);
        settings.game_exe.clone_from(&exe.path);
    }

    /// Whether `settings` name the game this window keeps.
    pub(super) fn keeps_the_game_of(&self, settings: &Settings) -> bool {
        let [folder, exe] = &self.halves;
        folder.path == settings.game_folder && exe.path == settings.game_exe
    }

    /// Takes the game of `settings`. The slots show it at once, unless a pick is undecided.
    pub(super) fn load_paths(&mut self, settings: &Settings) {
        let is_undecided = self.is_undecided();
        for (which, path) in [
            (Which::Folder, &settings.game_folder),
            (Which::Exe, &settings.game_exe),
        ] {
            let half = self.half_mut(which);
            half.path.clone_from(path);
            half.by_hand = path.is_some();
            if !is_undecided {
                self.show_half(which);
            }
        }
    }

    /// Shows the game's half in its slot. A slot that plays that path already stays as it is, with
    /// how it was found.
    pub(super) fn show_half(&mut self, which: Which) {
        let path = self.half(which).path.clone();
        if self.beneath(which).path() == path.as_deref() {
            return;
        }
        let slot = path.map_or(Slot::Empty, |path| Slot::Filled {
            path,
            origin: Origin::Chosen,
        });
        self.put(which, slot);
    }

    /// Whether the pick in this slot found several games, of which the person picked none yet. A
    /// list for the other slot's pick names no path of its own.
    fn lists_games(&self, which: Which) -> bool {
        matches!(self.beneath(which), Slot::Several { path: Some(_), .. })
    }

    /// Whether a pick has not said yet which game it is.
    fn is_undecided(&self) -> bool {
        [Which::Folder, Which::Exe].into_iter().any(|which| {
            self.lists_games(which) || matches!(self.beneath(which), Slot::Searching { .. })
        })
    }

    /// Makes what the slots hold the game, once no pick is undecided.
    pub(super) fn settle(&mut self) {
        if self.is_undecided() {
            return;
        }
        for which in [Which::Folder, Which::Exe] {
            let path = self.beneath(which).path().map(Path::to_path_buf);
            let half = self.half_mut(which);
            half.by_hand = path.is_some() && (half.by_hand || half.open);
            half.path = path;
            half.open = false;
            half.waiting = None;
        }
    }

    /// A folder typed before an exe that was just found good, whose search the exe cut off, is the
    /// game's only where its config reads. Elsewhere its own search goes on, which says what is
    /// wrong with it or where the game lies in it, and the exe waits for that answer.
    pub(super) fn look_at_the_folder_beside(&mut self) {
        if self.half(Which::Folder).open
            && let Some(folder) = self.beneath(Which::Folder).path().map(Path::to_path_buf)
            && find::title_id(&folder).is_err()
        {
            self.search(Which::Folder, folder, false);
        }
        if self.is_undecided() {
            self.half_mut(Which::Exe).waiting =
                self.beneath(Which::Exe).path().map(Path::to_path_buf);
        }
    }

    /// Puts a refusal in `which`: the picked path and its sentence stand in the slot, while the
    /// game stays what Play uses, both halves of it. A pick of the person's own in the other slot,
    /// whose search the refused one cut off, is searched from again: only that search says what
    /// belongs to it. Beside a list of several games Play is off, and the slot names no half of
    /// the game, but the exe that waits for the list.
    pub(super) fn refuse_pick(&mut self, which: Which, path: PathBuf, sentence: String) {
        let beside = super::other(which);
        let is_beside_a_list = self.lists_games(beside);
        let half = self.half_mut(which);
        half.open = half.waiting.is_some();
        let game_half = half.path.as_ref().filter(|_| !is_beside_a_list);
        let refused = Slot::Refused {
            path: Some(path),
            sentence,
            kept: half.waiting.as_ref().or(game_half).cloned(),
        };
        self.put(which, refused);
        self.half_mut(beside).waiting = None;
        if !self.half(beside).open {
            self.show_half(beside);
        } else if let Some(own) = self.beneath(beside).path().map(Path::to_path_buf) {
            self.search(beside, own, false);
        }
    }

    /// Whether the slot `which` keeps what it holds when the other slot's pick brought nothing
    /// for it, or the window closed while that pick still searched: a folder the person chose or
    /// the settings saved can go with any exe, and a path picked by hand that is not yet one
    /// game's stays with it; what a search found goes with the pick it came from.
    pub(super) fn stays_beside_a_pick(&self, which: Which) -> bool {
        if self.lists_games(which) {
            return true;
        }
        let half = self.half(which);
        let goes_with_any = match which {
            Which::Folder => true,
            Which::Exe => self.half(Which::Folder).path.is_none(),
        };
        self.beneath(which).path().is_some() && (half.open || (half.by_hand && goes_with_any))
    }

    /// Play pressed: when something Play itself waits for stands in its way, the click is kept
    /// and starts the game once every wait has answered.
    #[cfg(any(target_os = "linux", windows))]
    pub(super) fn press_play(&mut self) {
        if self.question_stands() {
            self.forget_kept_play();
            return;
        }
        if self.job.is_none()
            && crate::ui::view::missing_file(&self.screen).is_none()
            && self.play_waiting()
            && let Some(choice) = self.play_choice()
        {
            self.play_kept = Some(choice);
            self.give_up_paths();
            return;
        }
        self.begin(play::Kind::Game);
    }

    /// Play starts with what the window shows: a window of the desktop that was still to change it
    /// is given up. One that saves a file goes on.
    #[cfg(any(target_os = "linux", windows))]
    pub(super) fn give_up_paths(&mut self) {
        self.give_up_window(|choice| {
            matches!(
                choice,
                Choice::Slot(_) | Choice::DataFolder | Choice::ExtraFolder | Choice::SettingsFile
            )
        });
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
    /// of them answered, unless what it was for changed, a question opened, or the window is
    /// closing. A chooser that opens drops the click by itself. A wait that ended in a refusal
    /// drops it too, and the line beside Play says why.
    #[cfg(any(target_os = "linux", windows))]
    pub(super) fn go_on_with_play(&mut self) {
        let Some(choice) = self.play_kept.as_ref() else {
            return;
        };
        if self.screen.close
            || self.job.is_some()
            || self.question_stands()
            || self.play_choice().as_ref() != Some(choice)
        {
            self.forget_kept_play();
            return;
        }
        self.catch_up();
        // The answer just taken can call for a look at larp's files, which only the next screen
        // would start: after a restore, or the first one once the system check is there.
        self.look_at_changes();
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
    /// [`Self::stays_beside_a_pick`]. A folder whose search an exe picked after it cut off is
    /// none of the game's: the folder from before comes back beside that exe.
    pub(super) fn keep_typed_search(&mut self) {
        let is_exe_later = self.half(Which::Exe).waiting.is_some()
            || matches!(self.beneath(Which::Exe), Slot::Searching { .. });
        let is_folder_dropped =
            is_exe_later && self.half(Which::Folder).open && !self.lists_games(Which::Folder);
        if is_folder_dropped {
            self.half_mut(Which::Folder).open = false;
            self.put(Which::Folder, Slot::Empty);
            self.show_half(Which::Folder);
        }
        let typed =
            [Which::Folder, Which::Exe]
                .into_iter()
                .find_map(|which| match self.beneath(which) {
                    Slot::Searching { path, .. } if self.half(which).open => {
                        Some((which, path.clone()))
                    }
                    _ => None,
                });
        let kept = match typed {
            Some((which, path)) => {
                let chosen = Slot::Filled {
                    path,
                    origin: Origin::Chosen,
                };
                self.put(which, chosen);
                which
            }
            None if is_folder_dropped => Which::Exe,
            None => return,
        };
        self.empty_other(super::other(kept), Slot::Empty);
        self.cancel = None;
        self.settle();
        self.save();
    }
}
