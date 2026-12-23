//! The Add to Steam page's work beside the window: one press asks the engine to add SixStar's
//! shortcut to every Steam account, on a thread of its own.

use std::sync::Arc;
use std::thread;

use super::{Message, Worker, deliver, words};
use crate::engine::steam;
use crate::ui::screen::{Page, Section, SteamLine, SteamPage};

#[derive(Default)]
pub(super) struct Work {
    /// Counts presses; only the latest answer is shown.
    press: u64,
    /// A press is under way.
    pub(super) working: bool,
    /// The press under way, to join once it answered or the window closes.
    thread: Option<thread::JoinHandle<()>>,
    /// The last press's report, kept to look again at Flatpak Steam's permission while the page
    /// shows its command.
    last: Option<steam::Report>,
}

impl Worker {
    /// This computer's Steam places and SixStar's own file, with the home folder of the window.
    /// `None` when SixStar's file cannot be named: it was replaced or deleted while SixStar runs,
    /// or there is no home folder.
    fn steam_places(&self) -> Option<steam::Places> {
        let config = self.parts.folders.as_ref().ok()?.config.clone();
        let mut places = steam::Places::this(config)?;
        if let Some(home) = &self.parts.home
            && home != &places.home
        {
            places.home.clone_from(home);
            places.data_home = None;
        }
        Some(places)
    }

    /// While the Add to Steam page shows its command, the Flatpak permission is looked at again
    /// each screen: a person who ran the command sees the page change when they come back or look
    /// at the window again.
    pub(super) fn show_steam(&mut self) {
        if !matches!(self.screen.page, Page::Settings(Section::AddToSteam)) {
            return;
        }
        if !self.steam.working {
            self.recheck_steam_grant();
        }
    }

    fn recheck_steam_grant(&mut self) {
        let Some(report) = self.steam.last.as_ref() else {
            return;
        };
        if report.flatpak_grant != steam::FlatpakGrant::Missing {
            return;
        }
        let Some(places) = self.steam_places() else {
            return;
        };
        let roots = steam::roots(&places);
        let grant = steam::flatpak_grant(&roots, &places);
        if grant == report.flatpak_grant {
            return;
        }
        let Some(report) = self.steam.last.as_mut() else {
            return;
        };
        report.flatpak_grant = grant;
        let (lines, command, added) = words::steam_report(report);
        self.screen.steam.lines = lines;
        self.screen.steam.command = command;
        self.screen.steam.added = added;
    }

    /// The person pressed Add to Steam: asks the engine on a thread of its own.
    pub(super) fn steam_add(&mut self) {
        if !matches!(self.screen.page, Page::Settings(Section::AddToSteam)) {
            return;
        }
        if self.steam.working || self.screen.steam.added {
            return;
        }
        let Some(places) = self.steam_places() else {
            self.log(
                "the file to add to Steam",
                &"it was replaced or deleted while SixStar runs",
            );
            self.steam.last = None;
            *self.screen.steam = SteamPage {
                working: false,
                added: false,
                lines: vec![SteamLine {
                    text: words::STEAM_NO_FILE.to_owned(),
                    error: true,
                }],
                command: String::new(),
            };
            return;
        };
        self.steam.press = self.steam.press.wrapping_add(1);
        let number = self.steam.press;
        self.steam.working = true;
        self.steam.last = None;
        *self.screen.steam = SteamPage {
            working: true,
            added: false,
            lines: Vec::new(),
            command: String::new(),
        };
        let sender = self.sender.clone();
        let log = Arc::clone(&self.parts.log);
        let thread = thread::Builder::new().name("steam".into()).spawn(move || {
            let roots = steam::roots(&places);
            let report = steam::add(&roots, &places, steam::running);
            deliver(&sender, Message::SteamAdded(number, Box::new(report)));
        });
        match thread {
            Ok(thread) => self.steam.thread = Some(thread),
            Err(error) => {
                log(&format!("the Steam thread: {error}"));
                self.steam.working = false;
                *self.screen.steam = SteamPage {
                    working: false,
                    added: false,
                    lines: vec![SteamLine {
                        text: words::FAULT.to_owned(),
                        error: true,
                    }],
                    command: String::new(),
                };
            }
        }
    }

    /// What the press of this number found and did.
    pub(super) fn steam_added(&mut self, number: u64, report: &steam::Report) {
        if !self.steam.working || number != self.steam.press {
            return;
        }
        if let Some(thread) = self.steam.thread.take()
            && let Err(panic) = thread.join()
        {
            std::panic::resume_unwind(panic);
        }
        self.steam.working = false;
        self.steam.last = Some(report.clone());
        let (lines, command, added) = words::steam_report(report);
        *self.screen.steam = SteamPage {
            working: false,
            added,
            lines,
            command,
        };
    }

    /// Waits for the press under way before the window closes.
    pub(super) fn finish_steam(&mut self) {
        if let Some(thread) = self.steam.thread.take()
            && let Err(panic) = thread.join()
        {
            std::panic::resume_unwind(panic);
        }
    }
}
