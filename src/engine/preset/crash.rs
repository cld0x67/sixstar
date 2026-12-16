//! The known crash a game's end matches, if any.

use crate::engine::list::{Crash, Fix, List, Remedy, System};
use crate::engine::watch::{Ending, Verdict};

use super::{Card, Launch};

/// One game's end, with what a known crash is matched against.
#[derive(Debug, Clone, Copy)]
pub struct Run<'a> {
    pub ending: &'a Ending,
    pub system: System,
    pub card: Option<&'a Card>,
    /// larp's version as the list names it.
    pub larp: &'a str,
    /// What larp was started with.
    pub launch: &'a Launch,
}

/// The first fix of the list whose crash the run's end matches. A game that the person stopped or
/// that ended without an error gets none, and so does a fix whose setting already has its value or
/// whose name the Proton page's switches decide.
pub fn fix<'a>(list: &'a List, run: &Run<'_>) -> Option<&'a Fix> {
    let Verdict::Crashed(crashed) = &run.ending.verdict else {
        return None;
    };
    list.fixes.iter().find(|fix| {
        let wanted = match &fix.remedy {
            Remedy::Setting(setting) => {
                !setting.switch_decided()
                    && run.launch.value(setting.name()) != Some(setting.value())
            }
            Remedy::Step(_) => true,
        };
        wanted && matches(&fix.crash, crashed.code, run)
    })
}

/// Every condition the crash gives holds. A piece of the log is found within one line, exactly; a
/// piece of the card's name in any case. What the run does not tell holds no condition.
fn matches(crash: &Crash, code: Option<i32>, run: &Run<'_>) -> bool {
    let lines = &run.ending.last_lines;
    let logged = |piece: &String| lines.iter().any(|line| line.contains(piece.as_str()));
    let card = run.card;
    (crash.exit_codes.is_empty() || code.is_some_and(|code| crash.exit_codes.contains(&code)))
        && crash.log.iter().all(logged)
        && !crash.log_without.iter().any(logged)
        && crash.system.is_none_or(|system| system == run.system)
        && crash
            .maker
            .is_none_or(|maker| card.is_some_and(|card| card.maker == Some(maker)))
        && crash.card.as_ref().is_none_or(|piece| {
            card.is_some_and(|card| {
                card.name
                    .to_ascii_lowercase()
                    .contains(&piece.to_ascii_lowercase())
            })
        })
        && crash.memory_most.is_none_or(|most| {
            card.and_then(Card::memory)
                .is_some_and(|memory| memory <= most)
        })
        && (crash.larp.is_empty() || crash.larp.iter().any(|version| version == run.larp))
}
