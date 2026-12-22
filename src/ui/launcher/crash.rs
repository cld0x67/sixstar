//! After a crash: what is known of it, the one setting that ends it, and its report for the person
//! to share.

use std::path::PathBuf;
use std::sync::Arc;

use crate::engine::hardware::Card;
use crate::engine::launch::Outcome;
use crate::engine::list::{Fix, Remedy, Setting};
use crate::engine::preset::{self, Computer, Launch};
use crate::engine::watch::{self, About, Ending, Verdict};
use crate::ui::screen::{CopiedReport, CrashNews, Page, Spot};
use crate::ui::words;

use super::{Kind, PlayChoice, SYSTEM, Worker};

/// What a game was started with.
pub(super) struct Run {
    /// larp's official release by its version, or a maker's build by its name and version.
    pub(super) larp: String,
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

    fn last_crash(&self) -> Option<&Crashed> {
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

    /// Makes the change the crash's button names the person's own, and starts the game again.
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
        // An extra variable of the name counts over the preset's settings: the change goes where
        // the person set it.
        match self.more.extra_variables.get_mut(&name) {
            Some(own) => {
                *own = value;
                self.changed(Spot::Variables);
            }
            None => {
                self.more.profile_switches.insert(name, value);
                self.changed(Spot::Preset);
            }
        }
        self.begin(Kind::Game);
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
            larp: &crashed.run.larp,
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
        // The newest start stands first and is read already.
        if let Some(index) = log.and_then(|log| self.runs.iter().position(|run| *run == log))
            && index > 0
        {
            self.read_log(index);
        }
    }
}
