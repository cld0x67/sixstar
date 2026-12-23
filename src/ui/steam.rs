//! Shows the Add to Steam page and turns what a person does on it into [`Event`]s.

use std::rc::Rc;

use slint::ComponentHandle;

use super::screen::{Event, Screen};
use super::view::{printable, replace};
use crate::markup::{SteamLineView, SteamView};

/// Shows the Add to Steam page of `screen`.
pub(super) fn display(window: &super::AppWindow, screen: &Screen) {
    let view = window.global::<SteamView<'_>>();
    let page = &screen.steam;
    view.set_working(page.working);
    view.set_added(page.added);
    let lines: Vec<SteamLineView> = page
        .lines
        .iter()
        .map(|line| SteamLineView {
            text: printable(&line.text).into(),
            error: line.error,
        })
        .collect();
    replace(&view.get_lines(), lines, |model| view.set_lines(model));
    view.set_command(printable(&page.command).into());
}

/// Calls `report` for what a person does on the Add to Steam page, and copies its command.
pub(super) fn on_event(window: &super::AppWindow, report: &Rc<dyn Fn(Event)>) {
    let view = window.global::<SteamView<'_>>();
    view.on_add({
        let report = Rc::clone(report);
        move || report(Event::AddToSteam)
    });
    let weak = window.as_weak();
    view.on_copy_command(move || {
        if let Some(window) = weak.upgrade() {
            let command = window.global::<SteamView<'_>>().get_command();
            window.invoke_copy_text(command);
        }
    });
}
