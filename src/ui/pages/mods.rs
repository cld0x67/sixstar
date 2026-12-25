//! A warning may reach the window after another question. Only the chooser that started
//! here can open it, and an answer consumes that request before the worker replies.

use std::path::PathBuf;
use std::rc::Rc;

use slint::{ComponentHandle, SharedString};

use super::{AppWindow, Event, Screen, printable, replace, text};
use crate::markup::{Asking, ModCardView, ModOrigin, ModsView, Question};
use crate::ui::screen::{ModAction, Page};
use crate::ui::words;

pub(super) fn display(window: &AppWindow, screen: &Screen, folder_changed: bool) {
    let view = window.global::<ModsView<'_>>();
    let question = window.global::<Question<'_>>();
    let mods = &screen.mods;
    let current = question.get_mod_request();
    if screen.page == Page::Mods
        && !folder_changed
        && mods.request.is_some_and(|request| request != current)
    {
        return;
    }
    // Nobody knows what an unread folder holds: its reason stands there instead.
    view.set_empty(mods.cards.is_empty() && !(mods.unread && mods.status.is_some()));
    view.set_status(text(mods.status.as_deref()));
    view.set_status_is_fault(screen.faults.mods);
    view.set_problem(text(mods.problem.as_deref()));
    view.set_typing(mods.typing.is_some());
    view.set_typing_note(text(mods.typing.as_ref().map(|typing| typing.why.as_str())));
    view.set_typing_folder(mods.typing.as_ref().is_some_and(|typing| typing.folder));
    let is_working = mods.cards.iter().any(|card| card.work.is_some());
    view.set_enabled(mods.status.is_none() && !is_working);
    view.set_can_add((mods.status.is_none() || mods.choosing) && !is_working);
    replace(
        &view.get_cards(),
        mods.cards
            .iter()
            .map(|card| ModCardView {
                key: card.key.as_str().into(),
                name: printable(&card.name).into(),
                line: printable(&card.line).into(),
                origin: match card.source.as_str() {
                    words::MOD_CURATED => ModOrigin::Curated,
                    words::MOD_DELISTED => ModOrigin::Delisted,
                    // Whatever else it is called, nobody checked it.
                    _ => ModOrigin::Local,
                },
                source: printable(&card.source).into(),
                credits: printable(&card.credits).into(),
                installed: card.enabled.is_some(),
                on: card.enabled == Some(true),
                problem: text(card.problem.as_deref()),
                work: text(card.work.as_deref()),
                progress: card.progress.map_or(-1.0, |value| f32::from(value) / 100.0),
                cancel: card.cancel,
            })
            .collect(),
        |model| view.set_cards(model),
    );
    if screen.page != Page::Mods || folder_changed {
        question.invoke_discard_selection();
        if matches!(question.get_asking(), Asking::ImportMod | Asking::RemoveMod) {
            question.set_asking(Asking::Nothing);
        }
        return;
    }
    if let Some(warning) = &mods.warning
        && current != 0
        && warning.request == current
        && question.get_asking() == Asking::Nothing
    {
        view.set_warning_title(slint::format!("Add {}?", printable(&warning.name)));
        let copied = match warning.count {
            1 => "1 file is copied and turned on.".to_owned(),
            count => format!("{count} files are copied and turned on."),
        };
        view.set_warning(slint::format!(
            "SixStar doesn't check local mods. This code runs with the game's access and could \
             damage your files. {copied}"
        ));
        question.invoke_ask(Asking::ImportMod);
    } else if question.get_asking() == Asking::ImportMod && mods.warning.is_none() {
        question.invoke_discard_selection();
        question.set_asking(Asking::Nothing);
    }
}

pub(super) fn connect(window: &AppWindow, report: &Rc<dyn Fn(Event)>) {
    let view = window.global::<ModsView<'_>>();
    let action = |make: fn(String) -> ModAction| {
        let report = Rc::clone(report);
        move |key: SharedString| report(Event::Mod(make(key.to_string())))
    };
    let answer = |make: fn(i32) -> ModAction| {
        let report = Rc::clone(report);
        move |request| report(Event::Mod(make(request)))
    };
    view.on_install(action(ModAction::Install));
    view.on_remove(action(ModAction::Remove));
    view.on_cancel(action(ModAction::Cancel));
    view.on_confirm(answer(ModAction::Confirm));
    window
        .global::<Question<'_>>()
        .on_discard_mod(answer(ModAction::Discard));
    view.on_switch_mod({
        let report = Rc::clone(report);
        move |key, on| report(Event::Mod(ModAction::Enable(key.to_string(), on)))
    });
    view.on_choose({
        let report = Rc::clone(report);
        move |request, folder| {
            report(Event::Mod(if folder {
                ModAction::ChooseFolder(request)
            } else {
                ModAction::ChooseFile(request)
            }));
        }
    });
    view.on_typed({
        let report = Rc::clone(report);
        move |text| {
            report(Event::Mod(ModAction::Typed(PathBuf::from(text.as_str()))));
        }
    });
    view.on_stop_typing({
        let report = Rc::clone(report);
        move || report(Event::Mod(ModAction::StopTyping))
    });
}
