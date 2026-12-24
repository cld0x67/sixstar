//! After a crash: what is known of it, the one setting that ends it, and its report for the person
//! to share.

use std::path::PathBuf;
use std::sync::Arc;

use crate::engine::hardware::Card;
use crate::engine::launch::Outcome;
use crate::engine::launch::graphics::Error as GraphicsError;
use crate::engine::list::{Fix, Overrides, Remedy, Setting, Typed};
use crate::engine::preset::{self, Computer, Launch};
use crate::engine::watch::{self, About, Ending, Verdict};
use crate::ui::screen::{CopiedReport, CrashNews, Page, Spot};
use crate::ui::words;

use super::{Cause, Kind, PlayChoice, SYSTEM, Worker};

/// What a game was started with.
pub(super) struct Run {
    /// larp's official release by its version, a maker's build by its name and version, or the
    /// larp of a repository link by its host and owner and its version.
    pub(super) larp: String,
    /// The same for the copied report, which leaves the link out: a larp from a repository is
    /// named by its version and marked as not the official release there.
    pub(super) report_larp: String,
    /// It is larp's official release, the only one the known fixes are written for.
    pub(super) official: bool,
    pub(super) proton: String,
    pub(super) card: Option<Card>,
    pub(super) computer: Computer,
    pub(super) launch: Launch,
    pub(super) choice: Option<PlayChoice>,
}

/// A game that crashed.
pub(super) struct Crashed {
    run: Run,
    ending: Ending,
    log: PathBuf,
    fix: Option<Fix>,
    copied: Option<CopiedReport>,
}

impl Worker {
    /// What `outcome` is known for, when it is a crash.
    pub(super) fn crashed(&self, run: Run, outcome: &Outcome) -> Option<Crashed> {
        if !matches!(outcome.ending.verdict, Verdict::Crashed(_)) {
            return None;
        }
        // A maker's build can crash the same way for another reason, and no fix names one.
        let fix = self.updates.as_ref().filter(|_| run.official);
        let fix = fix.and_then(|updates| {
            updates.with_lists(|lists| {
                let run = preset::Run {
                    ending: &outcome.ending,
                    system: SYSTEM,
                    card: run.computer.card.as_ref(),
                    larp: &run.larp,
                    launch: &run.launch,
                };
                preset::fix(lists.current(), &run).cloned()
            })
        });
        Some(Crashed {
            run,
            ending: outcome.ending.clone(),
            log: outcome.log.clone(),
            fix,
            copied: None,
        })
    }

    pub(super) fn last_crash(&self) -> Option<&Crashed> {
        self.after.as_ref()?.crash.as_ref()
    }

    pub(super) fn crash_shown(&self) -> CrashNews {
        let Some(crashed) = self.last_crash() else {
            return CrashNews::default();
        };
        let Verdict::Crashed(crash) = &crashed.ending.verdict else {
            return CrashNews::default();
        };
        CrashNews {
            meaning: crash.known.map(words::meaning),
            cause: crashed.fix.as_ref().map(|fix| match &fix.remedy {
                Remedy::Setting(_) => fix.cause.clone(),
                Remedy::Step(step) => format!("{} {step}", fix.cause),
            }),
            fix: self
                .wanted_change(crashed)
                .map(|setting| setting.name().to_owned()),
            report: crashed.copied.clone(),
        }
    }

    /// The change that ends this crash, while Play would start what crashed and the setting still
    /// has another value.
    fn wanted_change<'a>(&self, crashed: &'a Crashed) -> Option<&'a Setting> {
        let Remedy::Setting(setting) = &crashed.fix.as_ref()?.remedy else {
            return None;
        };
        let same = crashed.run.choice.is_some() && self.play_choice() == crashed.run.choice;
        (same && self.next_value(setting.name()).as_deref() != Some(setting.value()))
            .then_some(setting)
    }

    /// Makes the change the crash's button names the person's own, settles that one option's
    /// record so the next start writes it over a value changed in larp's menu, and starts the
    /// game again. When the settings cannot be saved, the files cannot be settled or a game
    /// holds the lock, it says so beside Play and starts nothing.
    pub(super) fn apply_fix(&mut self) {
        if self.job.is_some() || self.ready_to_begin(Kind::Game).is_some() {
            return;
        }
        let wanted = self
            .last_crash()
            .and_then(|crashed| self.wanted_change(crashed))
            .cloned();
        let Some(setting) = wanted else {
            return;
        };
        let (name, value) = (setting.name().to_owned(), setting.value().to_owned());
        if let Some(data) = self.data_claimed()
            && matches!(crate::engine::launch::is_running(data.path()), Ok(true))
        {
            self.refused(
                Kind::Game,
                words::changes_error(&GraphicsError::Busy),
                Cause::Start,
            );
            return;
        }
        // An extra variable names the row under any of larp's names, and counts over the preset's
        // settings: the change goes to that one entry.
        let overrides = Overrides::of(&self.more);
        let typed = self
            .more
            .extra_variables
            .iter()
            .rev()
            .find_map(|(key, value)| match overrides.typed(key, value) {
                Typed::Row(setting) if setting.name() == name => Some(key.clone()),
                Typed::Row(_) | Typed::Variable | Typed::Taken | Typed::Refused(_) => None,
            });
        let in_extra = typed.is_some();
        let key = typed.unwrap_or_else(|| name.clone());
        let previous = if in_extra {
            self.more.extra_variables.get(&key).cloned()
        } else {
            self.more.profile_switches.get(&key).cloned()
        };
        let (spot, was_unsaved, was_spot) = (
            if in_extra {
                Spot::Variables
            } else {
                Spot::Preset
            },
            self.unsaved,
            self.unsaved_spot,
        );
        let target = if in_extra {
            &mut self.more.extra_variables
        } else {
            &mut self.more.profile_switches
        };
        target.insert(key.clone(), value);
        self.changed(spot);
        if self.unsaved {
            self.undo_fix(&key, in_extra, previous.as_deref());
            self.unsaved = was_unsaved;
            self.unsaved_spot = was_spot;
            self.refused(Kind::Game, words::NOT_SAVED.to_owned(), Cause::Start);
            return;
        }
        if !in_extra && let Err(error) = self.settle_files(&name) {
            self.undo_fix(&key, in_extra, previous.as_deref());
            self.save();
            self.unsaved_spot = self.unsaved.then_some(spot);
            self.refused(Kind::Game, words::changes_error(&error), Cause::Start);
            return;
        }
        self.begin(Kind::Game);
    }

    /// Puts the option `name` back to `previous` in the window's settings and the state's.
    fn undo_fix(&mut self, name: &str, in_extra: bool, previous: Option<&str>) {
        let restore = |target: &mut std::collections::BTreeMap<String, String>| match previous {
            Some(value) => {
                target.insert(name.to_owned(), value.to_owned());
            }
            None => {
                target.remove(name);
            }
        };
        if in_extra {
            restore(&mut self.more.extra_variables);
        } else {
            restore(&mut self.more.profile_switches);
        }
        if let Some(state) = self.state.as_mut() {
            let settings = state.settings_mut();
            if in_extra {
                restore(&mut settings.extra_variables);
            } else {
                restore(&mut settings.profile_switches);
            }
        }
    }

    /// Hands the window the report of the crash in front, without the person's names, folders and
    /// addresses.
    pub(super) fn copy_report(&mut self) {
        let Some(crashed) = self.last_crash() else {
            return;
        };
        let sources: Vec<&str> = self.more.sources.every_address().collect();
        let without = |line: &str| watch::without_sources(line, sources.iter().copied());
        // The addresses go first: a user name taken out of one would leave the rest of it.
        let mut ending = crashed.ending.clone();
        for line in &mut ending.last_lines {
            *line = without(line);
        }
        if let Verdict::Crashed(crash) = &mut ending.verdict {
            crash.line = crash.line.as_deref().map(without);
        }
        let card = crashed.run.card.as_ref().map(watch::Card::from);
        let about = About {
            larp: &crashed.run.report_larp,
            proton: &crashed.run.proton,
            card: card.as_ref(),
        };
        let text: Arc<str> = ending.report(&about, &self.parts.person, false).into();
        self.copies = self.copies.wrapping_add(1);
        let number = self.copies;
        if let Some(crashed) = self.after.as_mut().and_then(|after| after.crash.as_mut()) {
            crashed.copied = Some(CopiedReport { number, text });
        }
    }

    /// Opens Logs on the log of the crash in front.
    pub(super) fn open_full_log(&mut self) {
        let log = self.last_crash().map(|crashed| crashed.log.clone());
        self.open(Page::Logs);
        // The newest game stands first and is shown already.
        if let Some(index) = log.and_then(|log| {
            self.rows.iter().position(|row| {
                row.log.as_ref().is_some_and(|path| {
                    *path == log
                        || path
                            .file_name()
                            .is_some_and(|name| Some(name) == log.file_name())
                })
            })
        }) && index > 0
        {
            self.choose_row(index);
        }
    }
}
