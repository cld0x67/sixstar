//! The question about settings changed in the game: reading larp's files for the save set the
//! next start uses, keeping the changed values and putting SixStar's back.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;

use crate::engine::launch::graphics::{Change, Error as GraphicsError, Target};
use crate::engine::list::{Overrides, Rules, Setting};
use crate::engine::preset::Computer;
use crate::engine::saves::Saves;
use crate::engine::state::{DataFolder, OwnPreset, Profile, Settings};
use crate::ui::screen::{ChangedOption, Page, Spot, Stage};
use crate::ui::words;

use super::{Message, Worker, deliver, picture};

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
    /// With the lists off, the entries typed on the Proton page, which then reach the files too.
    typed: Option<Vec<(String, String)>>,
    /// The chosen build's rows and swaps, which decide what is asked about.
    rules: Rules,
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

/// A question the person closed with Escape.
struct PutOff {
    set: SetKey,
    /// The changes it asked about, each with how often the person had decided about its option.
    changes: Vec<(Change, u64)>,
}

impl PutOff {
    /// Whether `change` of `set` was asked about and put off. The game's value is the same, and
    /// SixStar's too unless something else than a decision about this very option moved it.
    fn holds(&self, set: &SetKey, change: &Change, settings: &Settings) -> bool {
        self.set == *set
            && self.changes.iter().any(|(asked, decisions)| {
                stored_name(asked) == stored_name(change)
                    && asked.file == change.file
                    && (asked.sixstar == change.sixstar
                        || *decisions == settings.decisions_on(&stored_name(change)))
            })
    }
}

/// The name the person's change of the option is saved under.
fn stored_name(change: &Change) -> Cow<'static, str> {
    match &change.custom {
        Some((section, key)) => Setting::custom_name(*section, key).into(),
        None => change.name.into(),
    }
}

/// What the window knows of the changed-in-game question.
#[derive(Default)]
pub(super) struct Work {
    /// The question closed with Escape, until the next game or opening.
    put_off: Option<PutOff>,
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
    /// Other files or settings were put in place that no look has answered for yet.
    pub(super) moved: bool,
    epoch: u64,
    /// The threads of the checks and answers under way, to join when the window closes.
    threads: Vec<thread::JoinHandle<()>>,
}

impl Work {
    /// Whether a look at larp's changed files runs now, which Play waits for.
    pub(super) fn look_pending(&self) -> bool {
        self.in_flight.is_some()
    }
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
        self.changes.put_off = None;
        self.changes.ask_again = true;
    }

    /// A restore, an import or a switch of the save set put other files in place: ask about them
    /// once more, and before the next game starts.
    pub(super) fn files_moved(&mut self) {
        self.changes_ended();
        self.changes.moved = true;
    }

    /// Whether a start waits for the look at files that were moved, which runs now: it is kept as
    /// a click on Play is.
    pub(super) fn wait_for_look(&mut self) -> bool {
        let waits = self.changes.moved && self.changes.in_flight.is_some();
        if waits {
            self.play_kept = self.play_choice();
        }
        waits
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
        let mut changes = std::mem::take(&mut self.changes.open);
        if changes.is_empty() {
            // A look that began under the question took its changes away: what the last one found
            // is what the person closed.
            changes.clone_from(&self.changes.known);
        }
        self.changes.put_off = set.map(|set| PutOff {
            set,
            changes: changes
                .into_iter()
                .map(|change| {
                    let decisions = self.more.decisions_on(&stored_name(&change));
                    (change, decisions)
                })
                .collect(),
        });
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
        let Some((_, settings)) = self.current_settings() else {
            return;
        };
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
                    let target = window_target(
                        data.path(),
                        &root,
                        title,
                        &settings,
                        &preset,
                        &own,
                        updates.as_deref(),
                    );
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

    /// Whether the person's answer to the question is being carried out beside the window.
    pub(super) fn answering_changes(&self) -> bool {
        self.changes.answered.is_some()
    }

    /// Waits for the checks and answers under way before the window closes: an answer that puts
    /// files back is not cut off, and each holds the claim on the data folder until it ends.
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
        let (set_changed, inputs_changed) = current.as_ref().map_or((false, false), |(key, _)| {
            self.changes
                .last_checked
                .as_ref()
                .map_or((true, false), |last| {
                    (last.set != key.set, last.inputs != key.inputs)
                })
        });
        if inputs_changed {
            // A change on the page can show a value the game changed that the page hid: look at
            // the files again, and let Play wait for the look as after a restore or an import.
            self.changes.ask_again = true;
            self.changes.moved = true;
        }
        if let Some((key, settings)) = current {
            let settled = self.report.is_some()
                || !matches!(
                    &self.more.profile,
                    Profile::Automatic { .. } | Profile::Unknown { .. }
                );
            // A look of the same key under way may miss a change made after it began: the recheck
            // stays for the look after it, and is taken when a look is asked for or none is.
            let refresh = self.changes.recheck;
            let pending =
                self.changes.in_flight.is_some() && self.changes.pending_key.as_ref() == Some(&key);
            let want = self.changes.ask_again || set_changed || (refresh && !pending);
            if settled && !running && want {
                self.changes.recheck = false;
                let keep_open = refresh && !self.changes.ask_again && !set_changed;
                self.dispatch_check(key, settings, keep_open);
            } else if !pending {
                self.changes.recheck = false;
            }
        }
        let crash =
            self.screen.page == Page::Main && matches!(self.screen.stage, Stage::Crashed(_));
        let showing = possible && !running && !crash && !self.changes.open.is_empty();
        let changes = &mut self.screen.changes;
        changes.showing = showing;
        changes.busy = self.changes.answered.is_some();
        changes.problem.clone_from(&self.changes.error);
        changes.rows = self
            .changes
            .open
            .iter()
            .map(|change| ChangedOption {
                // larp has no label for a line of the person's own: its key names it.
                label: change
                    .custom
                    .as_ref()
                    .map_or_else(|| change.label.to_owned(), |(_, key)| key.clone()),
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
        self.changes.moved = false;
        if let Some(opened) = opened {
            self.changes.known.clone_from(&opened);
            // An answer takes every open change, so one that was never asked about brings the
            // question back with those that were put off.
            let put_off = self.changes.put_off.as_ref().is_some_and(|put_off| {
                let mut opened = opened.iter();
                opened.all(|change| put_off.holds(&key.set, change, &self.more))
            });
            self.changes.open = if put_off { Vec::new() } else { opened };
        } else {
            self.changes.known.clear();
            self.changes.open.clear();
        }
    }

    /// Whether a question over Play stands, which takes a click instead of a start behind it. The
    /// crash panel stands in front of it, and its button is an answer of its own.
    pub(super) fn question_stands(&self) -> bool {
        !self.changes.open.is_empty() && self.last_crash().is_none()
    }

    /// Takes the answer of Keep or Go back.
    pub(super) fn changes_answered(&mut self, number: u64, answered: Answered) {
        if self.changes.answered != Some(number) {
            return;
        }
        self.changes.answered = None;
        match answered {
            Answered::Kept(Ok(changes)) => {
                let answered: BTreeSet<String> = changes.keys().cloned().collect();
                let before = self.more.clone();
                for (name, value) in changes {
                    // A typed entry of the row counts over a single change.
                    if let Some(entry) = self.typed_entry(&name) {
                        self.more.extra_variables.insert(entry, value);
                    } else {
                        self.more.decided(&name);
                        self.more.profile_switches.insert(name, value);
                    }
                }
                self.changed(Spot::Preset);
                if self.unsaved {
                    // The settings file lacks the kept values: they are put back and the question
                    // stays open with its changes and says why, so the next start asks again
                    // rather than recording a value the settings do not hold.
                    self.put_options_back(&before);
                    self.changes.error = Some(words::NOT_SAVED.to_owned());
                } else {
                    self.changes.open.clear();
                    self.changes.known.clear();
                    self.changes.error = None;
                    self.changes.last_checked = None;
                    self.changes.put_off = None;
                    self.record_files(&answered);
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
        let last = self.changes.last_checked.replace(key.clone());
        if last.is_none_or(|last| last.set != key.set) {
            // What another save set's files held says nothing of these.
            self.changes.known.clear();
        }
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
                        window_target(
                            data.path(),
                            &root,
                            title,
                            &settings,
                            &preset,
                            &own,
                            updates.as_deref(),
                        )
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
        #[cfg(target_os = "linux")]
        let build = crate::engine::builds::saves_build_id(&settings, &data);
        #[cfg(not(target_os = "linux"))]
        let build = settings.build.clone();
        let rules = crate::engine::builds::chosen_rules(self.updates.as_deref(), &data, &settings)
            .map_or_else(Rules::default, |(_, rules)| rules);
        let set = SetKey {
            build: if private { build } else { None },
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
            typed: Overrides::of(&settings).lists_off().then(|| {
                let typed = settings.launch_overrides();
                typed
                    .map(|(name, value)| (name.clone(), value.clone()))
                    .collect()
            }),
            rules,
        };
        Some((Key { set, inputs }, settings))
    }

    pub(super) fn data_claimed(&mut self) -> Option<DataFolder> {
        self.state.as_mut()?.judge().ok()
    }

    /// The preset settings the next start gives larp for `settings` on `computer`.
    fn preset_of(
        updates: Option<&Arc<crate::engine::update::Updates>>,
        computer: &Computer,
        settings: &Settings,
    ) -> Vec<Setting> {
        picture::launch_of(updates.map(Arc::as_ref), computer, settings)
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
    /// saved. `answered` holds the options the person answered Keep for. A refusal leaves the
    /// record as it was, so the next start asks again.
    fn record_files(&mut self, answered: &BTreeSet<String>) {
        let result = self.with_files_target(|target| target.record_files(answered));
        if let Err(error) = result {
            self.log("the record of the game's settings files", &error);
        }
    }

    /// Records the file's value of the one option `name` as settled, so that the next start gives
    /// larp SixStar's value over the game's change. A refusal leaves the record as it was.
    pub(super) fn settle_files(&mut self, name: &str) -> Result<(), GraphicsError> {
        self.with_files_target(|target| target.settle(name))
    }

    /// Runs `read` on the target of larp's files for the next start, from the settings now in
    /// memory and the data folder they name.
    fn with_files_target<T>(
        &mut self,
        read: impl FnOnce(&Target<'_>) -> Result<T, GraphicsError>,
    ) -> Result<T, GraphicsError> {
        let Some((_, settings)) = self.current_settings() else {
            return Err(GraphicsError::File {
                path: self.data_folder().unwrap_or_default(),
                reason: "the settings are not open".to_owned(),
            });
        };
        let Some(data) = self.data_claimed() else {
            return Err(GraphicsError::File {
                path: self.data_folder().unwrap_or_default(),
                reason: "the data folder is not open".to_owned(),
            });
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
        let saves = Saves::open(data.clone(), &settings).map_err(|error| GraphicsError::File {
            path: data.path().to_owned(),
            reason: error.to_string(),
        })?;
        let root = saves.root();
        let title = saves.id();
        let target = window_target(
            data.path(),
            &root,
            title,
            &settings,
            &preset,
            &own,
            self.updates.as_deref(),
        );
        read(&target)
    }
}

fn window_target<'a>(
    data: &'a Path,
    root: &'a Path,
    title: u32,
    settings: &'a Settings,
    preset: &'a [Setting],
    own: &'a [(&'static str, &'static str)],
    updates: Option<&crate::engine::update::Updates>,
) -> Target<'a> {
    let rules = crate::engine::builds::chosen_rules(updates, data, settings)
        .map_or_else(Rules::default, |(_, rules)| rules);
    Target::new(data, root, title, settings, preset)
        .with_own(own)
        .with_rules(rules)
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

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::sync::Arc;
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;
    use crate::engine::hardware::{Report, SystemFacts};
    use crate::engine::list::Lists;
    use crate::engine::update::Updates;
    use crate::ui::launcher::tests::{home_folders, parts_on};
    use crate::ui::screen::Event;

    /// A window whose look at larp's files, number 1, runs until the test hands its answer in,
    /// with what it was asked for. `moved`: it is the look after files were put in place.
    fn looking(root: &Path, moved: bool) -> (Worker, mpsc::Receiver<Message>, Key) {
        let (folders, _) = home_folders(root);
        let updates = Arc::new(
            Updates::start(
                Lists::open(&folders.config),
                &folders.config,
                None,
                false,
                |_| {},
            )
            .expect("the update thread"),
        );
        let parts = parts_on(root, folders, updates);
        let (sender, receiver) = mpsc::channel();
        let mut worker = Worker::new(parts, Box::new(|_| {}), sender);
        worker.open_state();
        // The window opens with the automatic pick and no report: no look at the files runs yet.
        worker.show();
        worker.report = Some(Report {
            cards: Vec::new(),
            card: None,
            wayland: None,
            memory: None,
            threads: None,
            display: None,
            system: SystemFacts::default(),
            problems: Vec::new(),
        });
        let (key, _) = worker.current_settings().expect("the settings are open");
        worker.changes.epoch = 1;
        worker.changes.in_flight = Some(1);
        worker.changes.moved = moved;
        worker.changes.pending_key = Some(key.clone());
        worker.changes.last_checked = Some(key.clone());
        (worker, receiver, key)
    }

    /// Play pressed while the window looks at larp's files waits for the look and starts once it
    /// has answered.
    #[test]
    fn play_waits_for_a_look_at_the_files() {
        let folder = tempfile::tempdir().unwrap();
        let (mut worker, receiver, key) = looking(folder.path(), true);
        worker.event(Event::Play);
        assert!(worker.job.is_none(), "Play started before the look ended");
        assert!(worker.play_kept.is_some(), "the click was dropped");
        worker.changes_checked(1, &key, Some(Vec::new()));
        worker.go_on_with_play();
        assert!(worker.job.is_some(), "Play did not start after the look");
        while worker.job.is_some() {
            let message = receiver
                .recv_timeout(Duration::from_secs(30))
                .expect("the job's answer");
            if let Message::Job(number, told) = message {
                worker.told(number, told);
            }
        }
    }

    /// A click on Play that waits for the look at moved files goes with a chooser that opens
    /// meanwhile, as it does over every other wait.
    #[test]
    fn a_chooser_drops_the_click_that_waits_for_moved_files() {
        let folder = tempfile::tempdir().unwrap();
        let (mut worker, _receiver, key) = looking(folder.path(), true);
        worker.event(Event::Play);
        worker.event(Event::ChooseFolder);
        worker.changes_checked(1, &key, Some(Vec::new()));
        worker.go_on_with_play();
        assert!(
            worker.job.is_none(),
            "the game started behind the open chooser"
        );
    }

    /// Play pressed while the window looks at larp's files again waits for that look, and does not
    /// start the game under a question it opens.
    #[test]
    fn play_waits_for_a_recheck_of_the_files() {
        let folder = tempfile::tempdir().unwrap();
        let (mut worker, _receiver, key) = looking(folder.path(), false);
        worker.event(Event::Play);
        assert!(worker.job.is_none(), "Play started before the look ended");
        assert!(worker.play_kept.is_some(), "the click was dropped");

        let change = Change {
            name: "LARP_HDR",
            key: "HDR",
            label: "HDR",
            sixstar: "off".to_owned(),
            file: "on".to_owned(),
            custom: None,
        };
        worker.changes_checked(1, &key, Some(vec![change]));
        worker.go_on_with_play();
        assert!(worker.question_stands(), "the question did not open");
        assert!(
            worker.job.is_none(),
            "Play started the game under the question"
        );
    }

    /// A recheck asked for while a look of the same key is under way waits for that look, looks
    /// once more after it, and does not loop.
    #[test]
    fn a_recheck_while_a_look_is_under_way_looks_once_more_after_it() {
        let folder = tempfile::tempdir().unwrap();
        let (mut worker, _receiver, key) = looking(folder.path(), false);
        worker.recheck_changes();
        worker.show();
        assert_eq!(worker.changes.in_flight, Some(1), "no second look began");
        assert!(
            worker.changes.recheck,
            "the recheck was lost during the look"
        );

        worker.changes_checked(1, &key, None);
        worker.show();
        let again = worker.changes.in_flight;
        assert!(again.is_some_and(|number| number != 1), "no look followed");
        assert!(!worker.changes.recheck, "the recheck stayed after its look");

        worker.changes_checked(again.unwrap(), &key, None);
        worker.show();
        assert_eq!(worker.changes.in_flight, None, "a look looped after it");
        worker.finish_changes();
    }
}
