//! The question about settings changed in the game: reading larp's files for the save set the
//! next start uses, keeping the changed values and putting SixStar's back.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;

use crate::engine::launch::graphics::{Change, Error as GraphicsError, Target};
use crate::engine::list::{Setting, export};
use crate::engine::preset::{Computer, Launch};
use crate::engine::saves::Saves;
use crate::engine::state::{DataFolder, OwnPreset, Profile, Settings};
use crate::ui::screen::{ChangedOption, Page, Spot, Stage};
use crate::ui::words;

use super::{Message, Worker, deliver, play};

/// What the next start uses for a save set: its data folder, game, build and save set root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SetKey {
    data: PathBuf,
    folder: PathBuf,
    exe: PathBuf,
    build: Option<String>,
    private: bool,
    title: u32,
}

/// What decides SixStar's values in larp's files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct InputsKey {
    computer: Computer,
    profile: Profile,
    switches: BTreeMap<String, String>,
    own: Vec<OwnPreset>,
}

/// A save set and the settings the next start gives larp.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Key {
    pub(super) set: SetKey,
    inputs: InputsKey,
}

/// What the person answered on the changed-in-game question.
pub(super) enum Answered {
    Kept(Result<BTreeMap<String, String>, GraphicsError>),
    Restored(Result<(), GraphicsError>),
}

/// What the window knows of the changed-in-game question.
#[derive(Default)]
pub(super) struct Work {
    /// The save set whose question the person closed with Escape.
    dismissed: Option<SetKey>,
    /// The key of the last check asked, so an unchanged window does not ask again.
    last_checked: Option<Key>,
    /// The key of the check under way.
    pending_key: Option<Key>,
    in_flight: Option<u64>,
    open: Vec<Change>,
    /// The open changes the last check found, kept beyond Escape so the memory warning beside
    /// Play speaks of the values larp gets from the files.
    pub(super) known: Vec<Change>,
    answered: Option<u64>,
    error: Option<String>,
    /// A game ended or the window opened: ask even for a key already checked.
    ask_again: bool,
    /// The window came to the front: look once more, for a game that changed the files outside
    /// it or for changes in them.
    recheck: bool,
    epoch: u64,
    /// The threads of the checks and answers under way, joined before the window gives its data
    /// folder claim back.
    threads: Vec<thread::JoinHandle<()>>,
}

/// What the person answered.
#[derive(Clone, Copy)]
pub(super) enum Answer {
    Keep,
    Restore,
}

impl Worker {
    /// A game ended: ask about its changes once more.
    pub(super) fn changes_ended(&mut self) {
        self.changes.dismissed = None;
        self.changes.ask_again = true;
    }

    /// Escape on the changed-in-game question: silent until the next game or opening.
    pub(super) fn dismiss_changes(&mut self) {
        if self.changes.answered.is_some() {
            return;
        }
        let set = self
            .changes
            .last_checked
            .as_ref()
            .map(|key| key.set.clone())
            .or_else(|| self.current_settings().map(|(key, _)| key.set));
        self.changes.dismissed = set;
        self.changes.open.clear();
        self.changes.error = None;
    }

    /// Keeps or restores the changed values, beside the window.
    pub(super) fn answer_changes(&mut self, answer: Answer) {
        if self.changes.answered.is_some() || self.changes.open.is_empty() {
            return;
        }
        if self.job.is_some() || self.external_game.is_some() {
            return;
        }
        let Some((key, settings)) = self.current_settings() else {
            return;
        };
        if self.changes.dismissed.as_ref() == Some(&key.set) {
            return;
        }
        let Some(data) = self.data_claimed() else {
            return;
        };
        if crate::engine::launch::is_running(data.path()).unwrap_or(false) {
            self.changes.error = Some(words::changes_error(&GraphicsError::Busy));
            return;
        }
        let computer = self.computer();
        let preset = Self::preset_of(self.updates.as_ref(), &computer, &settings);
        let card = self.card();
        let updates = self.updates.clone();
        self.changes.epoch = self.changes.epoch.wrapping_add(1);
        let number = self.changes.epoch;
        self.changes.answered = Some(number);
        self.changes.error = None;
        let sender = self.sender.clone();
        let log = Arc::clone(&self.parts.log);
        let spawned = thread::Builder::new()
            .name("graphics answer".to_owned())
            .spawn(move || {
                let outcome = (|| -> Result<Answered, GraphicsError> {
                    let saves = Saves::open(data.clone(), &settings).map_err(|error| {
                        GraphicsError::File {
                            path: data.path().to_owned(),
                            reason: error.to_string(),
                        }
                    })?;
                    let root = saves.root();
                    let title = saves.id();
                    let own = window_own_defaults(
                        data.path(),
                        card.as_ref(),
                        &settings,
                        updates.as_deref(),
                    );
                    let target =
                        Target::new(data.path(), &root, title, &settings, &preset).with_own(&own);
                    match answer {
                        Answer::Keep => Ok(Answered::Kept(target.keep())),
                        Answer::Restore => Ok(Answered::Restored(target.restore())),
                    }
                })();
                let answered = match outcome {
                    Ok(answered) => answered,
                    Err(error) => match answer {
                        Answer::Keep => Answered::Kept(Err(error)),
                        Answer::Restore => Answered::Restored(Err(error)),
                    },
                };
                deliver(&sender, Message::ChangesAnswered(number, answered));
            });
        match spawned {
            Ok(thread) => {
                self.changes.threads.retain(|thread| !thread.is_finished());
                self.changes.threads.push(thread);
            }
            Err(error) => {
                log(&format!("the graphics answer thread: {error}"));
                self.changes.answered = None;
                self.changes.error = Some(words::FAULT.to_owned());
            }
        }
    }

    /// Whether a check of the game's settings files or an answer to its question runs beside the
    /// window.
    pub(super) fn changes_busy(&self) -> bool {
        self.changes.in_flight.is_some() || self.changes.answered.is_some()
    }

    /// Waits for the threads of the checks and answers to end before the window gives its data
    /// folder claim back.
    pub(super) fn finish_changes(&mut self) {
        for thread in self.changes.threads.drain(..) {
            if let Err(panic) = thread.join() {
                std::panic::resume_unwind(panic);
            }
        }
    }

    /// Looks whether changes are open for the save set the next start uses and what it would give
    /// larp, asking as a game ends or the window opens and re-checking when what counts changes.
    pub(super) fn look_at_changes(&mut self) {
        let running = self.job.is_some() || self.external_game.is_some();
        let current = self.current_settings();
        let possible = current.is_some();
        let dismissed = current
            .as_ref()
            .is_some_and(|(key, _)| self.changes.dismissed.as_ref() == Some(&key.set));
        let (set_changed, inputs_changed) = current.as_ref().map_or((false, false), |(key, _)| {
            self.changes
                .last_checked
                .as_ref()
                .map_or((true, true), |last| {
                    (last.set != key.set, last.inputs != key.inputs)
                })
        });
        if let Some((key, settings)) = current {
            let settled = self.report.is_some()
                || !matches!(
                    &self.more.profile,
                    Profile::Automatic { .. } | Profile::Unknown { .. }
                );
            let refresh = self.changes.recheck;
            self.changes.recheck = false;
            let pending =
                self.changes.in_flight.is_some() && self.changes.pending_key.as_ref() == Some(&key);
            let want = self.changes.ask_again
                || set_changed
                || (inputs_changed && !self.changes.open.is_empty())
                || (refresh && !pending);
            if settled && !running && !dismissed && want {
                let keep_open =
                    refresh && !self.changes.ask_again && !set_changed && !inputs_changed;
                self.dispatch_check(key, settings, keep_open);
            }
        }
        let crash =
            self.screen.page == Page::Main && matches!(self.screen.stage, Stage::Crashed(_));
        let showing = possible && !running && !crash && !dismissed && !self.changes.open.is_empty();
        let changes = &mut self.screen.changes;
        changes.showing = showing;
        changes.busy = self.changes.answered.is_some();
        changes.problem.clone_from(&self.changes.error);
        changes.rows = self
            .changes
            .open
            .iter()
            .map(|change| ChangedOption {
                label: change.label.to_owned(),
                sixstar: shown(&change.sixstar),
                game: shown(&change.file),
            })
            .collect();
    }

    /// Takes the answer of a check of the game's settings files.
    pub(super) fn changes_checked(&mut self, number: u64, key: &Key, opened: Option<Vec<Change>>) {
        if self.changes.in_flight != Some(number) {
            return;
        }
        self.changes.in_flight = None;
        if self.changes.pending_key.as_ref() != Some(key) {
            self.changes.last_checked = None;
            return;
        }
        self.changes.pending_key = None;
        if let Some(opened) = opened {
            self.changes.known.clone_from(&opened);
            self.changes.open = opened;
        } else {
            self.changes.known.clear();
            self.changes.open.clear();
        }
    }

    /// Takes the answer of Keep or Go back.
    pub(super) fn changes_answered(&mut self, number: u64, answered: Answered) {
        if self.changes.answered != Some(number) {
            return;
        }
        self.changes.answered = None;
        match answered {
            Answered::Kept(Ok(changes)) => {
                let before: Vec<(String, Option<String>)> = changes
                    .keys()
                    .map(|name| (name.clone(), self.more.profile_switches.get(name).cloned()))
                    .collect();
                for (name, value) in changes {
                    self.more.profile_switches.insert(name, value);
                }
                self.changed(Spot::Preset);
                if self.unsaved {
                    // The settings file lacks the kept values: they are put back and the question
                    // stays open with its changes and says why, so the next start asks again
                    // rather than recording a value the settings do not hold.
                    for (name, value) in before {
                        match value {
                            Some(value) => {
                                self.more
                                    .profile_switches
                                    .insert(name.clone(), value.clone());
                                if let Some(state) = self.state.as_mut() {
                                    state.settings_mut().profile_switches.insert(name, value);
                                }
                            }
                            None => {
                                self.more.profile_switches.remove(&name);
                                if let Some(state) = self.state.as_mut() {
                                    state.settings_mut().profile_switches.remove(&name);
                                }
                            }
                        }
                    }
                    self.changes.error = Some(words::NOT_SAVED.to_owned());
                } else {
                    self.changes.open.clear();
                    self.changes.known.clear();
                    self.changes.error = None;
                    self.changes.last_checked = None;
                    self.changes.dismissed = None;
                    self.record_files();
                }
            }
            Answered::Restored(Ok(())) => {
                self.changes.open.clear();
                self.changes.known.clear();
                self.changes.error = None;
            }
            Answered::Kept(Err(error)) | Answered::Restored(Err(error)) => {
                self.log("the game's settings files", &error);
                self.changes.error = Some(words::changes_error(&error));
            }
        }
    }

    /// Asks about the files again when the window comes back to the front.
    pub(super) fn recheck_changes(&mut self) {
        self.changes.recheck = true;
    }

    fn dispatch_check(&mut self, key: Key, settings: Settings, keep_open: bool) {
        let Some(data) = self.data_claimed() else {
            return;
        };
        let computer = self.computer();
        let preset = Self::preset_of(self.updates.as_ref(), &computer, &settings);
        let card = self.card();
        let updates = self.updates.clone();
        self.changes.epoch = self.changes.epoch.wrapping_add(1);
        let number = self.changes.epoch;
        self.changes.in_flight = Some(number);
        self.changes.last_checked = Some(key.clone());
        self.changes.pending_key = Some(key.clone());
        self.changes.ask_again = false;
        if !keep_open {
            self.changes.open.clear();
        }
        self.changes.error = None;
        let sender = self.sender.clone();
        let log = Arc::clone(&self.parts.log);
        let spawned = thread::Builder::new()
            .name("graphics changes".to_owned())
            .spawn(move || {
                let opened = Saves::open(data.clone(), &settings)
                    .map_err(|error| error.to_string())
                    .and_then(|saves| {
                        let root = saves.root();
                        let title = saves.id();
                        let own = window_own_defaults(
                            data.path(),
                            card.as_ref(),
                            &settings,
                            updates.as_deref(),
                        );
                        Target::new(data.path(), &root, title, &settings, &preset)
                            .with_own(&own)
                            .open_changes()
                            .map_err(|error| error.to_string())
                    });
                let opened = match opened {
                    Ok(opened) => Some(opened),
                    Err(error) => {
                        log(&format!("the game's settings files: {error}"));
                        None
                    }
                };
                deliver(&sender, Message::ChangesChecked(number, key, opened));
            });
        match spawned {
            Ok(thread) => {
                self.changes.threads.retain(|thread| !thread.is_finished());
                self.changes.threads.push(thread);
            }
            Err(error) => {
                self.log("the graphics changes thread", &error);
                self.changes.in_flight = None;
                self.changes.pending_key = None;
                self.changes.last_checked = None;
            }
        }
    }

    /// The settings of the next start and the key they and the save set make.
    fn current_settings(&mut self) -> Option<(Key, Settings)> {
        let (judged, Ok(())) = self.judged.as_ref()? else {
            return None;
        };
        let title = judged.title?;
        let data = self.state.as_ref()?.data_folder().to_owned();
        let mut settings = self.state.as_ref()?.settings().clone();
        self.keep(&mut settings);
        let computer = self.computer();
        let private = settings.uses_private_saves(&data, title);
        let set = SetKey {
            build: if private {
                settings.build.clone()
            } else {
                None
            },
            data,
            folder: judged.game_folder.clone(),
            exe: judged.game_exe.clone(),
            private,
            title,
        };
        let inputs = InputsKey {
            computer,
            profile: settings.profile.clone(),
            switches: settings.profile_switches.clone(),
            own: settings.own_presets.clone(),
        };
        Some((Key { set, inputs }, settings))
    }

    fn data_claimed(&mut self) -> Option<DataFolder> {
        self.state.as_mut()?.judge().ok()
    }

    /// The preset settings the next start gives larp for `settings` on `computer`.
    fn preset_of(
        updates: Option<&Arc<crate::engine::update::Updates>>,
        computer: &Computer,
        settings: &Settings,
    ) -> Vec<Setting> {
        if let Some(updates) = updates {
            updates.with_lists(|lists| {
                play::pick_and_launch(
                    lists.current(),
                    computer,
                    &settings.profile,
                    &settings.profile_switches,
                    &settings.own_presets,
                )
                .1
            })
        } else {
            Launch::new(None, computer, &settings.profile_switches)
        }
        .settings
        .into_iter()
        .map(|applied| applied.setting)
        .collect()
    }

    /// The card the system check last named, if any.
    fn card(&self) -> Option<crate::engine::hardware::Card> {
        self.report
            .as_ref()
            .and_then(|report| report.card.clone())
            .or_else(|| self.known_card.clone())
    }

    /// The values SixStar gives larp itself for `settings` on this computer and data folder, as
    /// the next start plans them: the frame rate cap and the Windows defaults, and on Linux an AMD
    /// card's upscaler when the prepared larp brings its FSR loader.
    pub(super) fn own_defaults_for(
        &self,
        settings: &Settings,
    ) -> Vec<(&'static str, &'static str)> {
        window_own_defaults(
            self.data_folder()
                .as_deref()
                .unwrap_or_else(|| Path::new("")),
            self.card().as_ref(),
            settings,
            self.updates.as_deref(),
        )
    }

    /// Records larp's files as they are, once the settings with the person's kept changes were
    /// saved. A refusal leaves the record as it was, so the next start asks again.
    fn record_files(&mut self) {
        let Some((_, settings)) = self.current_settings() else {
            return;
        };
        let Some(data) = self.data_claimed() else {
            return;
        };
        let computer = self.computer();
        let preset = Self::preset_of(self.updates.as_ref(), &computer, &settings);
        let card = self.card();
        let own = window_own_defaults(
            data.path(),
            card.as_ref(),
            &settings,
            self.updates.as_deref(),
        );
        let result = (|| -> Result<(), GraphicsError> {
            let saves =
                Saves::open(data.clone(), &settings).map_err(|error| GraphicsError::File {
                    path: data.path().to_owned(),
                    reason: error.to_string(),
                })?;
            let root = saves.root();
            let title = saves.id();
            Target::new(data.path(), &root, title, &settings, &preset)
                .with_own(&own)
                .record_files()
        })();
        if let Err(error) = result {
            self.log("the record of the game's settings files", &error);
        }
    }
}

/// The values SixStar gives larp for the next start from `data` with `settings`, as
/// `launch::plan` finds them: the fixed ones, and on Linux the AMD upscaler's when the larp the
/// setup prepared has its FSR loader. Without a list or a data folder, only the fixed defaults.
fn window_own_defaults(
    data: &Path,
    card: Option<&crate::engine::hardware::Card>,
    settings: &Settings,
    updates: Option<&crate::engine::update::Updates>,
) -> Vec<(&'static str, &'static str)> {
    #[cfg(target_os = "linux")]
    {
        if data.as_os_str().is_empty() {
            return crate::engine::launch::graphics::own_defaults(None, Path::new(""));
        }
        match updates {
            Some(updates) => {
                crate::engine::launch::graphics::own_defaults_of(data, card, settings, updates)
            }
            None => crate::engine::launch::graphics::own_defaults(None, Path::new("")),
        }
    }
    #[cfg(windows)]
    {
        let _ = (data, card, settings, updates);
        crate::engine::launch::graphics::own_defaults(None, Path::new(""))
    }
}

fn shown(raw: &str) -> String {
    if raw == "default" {
        words::graphics_default_value().to_owned()
    } else {
        raw.to_owned()
    }
}

/// Reads a settings file and parses it as larp's export, beside the window.
pub(super) fn read_import(
    path: &std::path::Path,
    log: &super::Log,
) -> Result<export::Import, words::ImportProblem> {
    let bytes = match crate::engine::list::read_whole(path, export::MAX_BYTES) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Err(words::ImportProblem::Unreadable),
        Err(error) if error.kind() == std::io::ErrorKind::FileTooLarge => {
            return Err(words::ImportProblem::TooLarge);
        }
        Err(error) => {
            log(&format!("the import of the settings: {error}"));
            return Err(words::ImportProblem::Unreadable);
        }
    };
    match export::parse(&bytes) {
        Ok(import) if import.settings.is_empty() => Err(words::ImportProblem::NotSettings),
        Ok(import) => Ok(import),
        Err(export::ImportError::TooLarge) => Err(words::ImportProblem::TooLarge),
        Err(export::ImportError::NotText) => Err(words::ImportProblem::NotSettings),
    }
}
