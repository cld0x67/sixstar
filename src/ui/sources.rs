//! Shows the Sources page and turns what a person does on it into [`Event`]s. An address or host
//! that cannot be used is refused beside its field before anything is reported or saved.

use std::rc::Rc;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::screen::{Event, Screen, Spot};
use super::view::{path_view, printable, replace};
use super::words;
use crate::engine::state::SourceError;
use crate::markup::{PathView, SourcePartView, SourceRowView, SourcesView};

/// Shows the Sources page of `screen`.
pub(super) fn display(window: &super::AppWindow, screen: &Screen) {
    let view = window.global::<SourcesView<'_>>();
    let settings = &screen.more.sources;
    // One sentence a line: a newline is no control character for the person to see.
    let saved = |spot: Spot, problem: Option<&str>| -> String {
        let mut lines = Vec::new();
        if let Some(problem) = problem {
            lines.push(printable(problem));
        }
        if screen.more.unsaved == Some(spot) {
            lines.push(words::NOT_SAVED.to_owned());
        }
        lines.join("\n")
    };
    view.set_locked_note(printable(settings.locked.as_deref().unwrap_or("")).into());
    if settings.locked.is_some() {
        view.set_adding(-1);
        view.set_add_refused(SharedString::new());
    }
    let rows: Vec<SourceRowView> = settings
        .rows
        .iter()
        .map(|row| {
            let spot = match row.kind.part() {
                Some(part) => Spot::SourcePart(part),
                None => Spot::SourceHosts,
            };
            SourceRowView {
                kind: kind_view(row.kind),
                title: printable(&row.name).into(),
                added: ModelRc::new(VecModel::from(
                    row.added
                        .iter()
                        .map(|address| path_view(std::path::Path::new(address)))
                        .collect::<Vec<PathView>>(),
                )),
                official: ModelRc::new(VecModel::from(
                    row.official
                        .iter()
                        .map(|address| path_view(std::path::Path::new(address)))
                        .collect::<Vec<PathView>>(),
                )),
                problem: saved(spot, None).into(),
            }
        })
        .collect();
    replace(&view.get_rows(), rows, |model| view.set_rows(model));
}

fn kind_view(kind: super::screen::SourceKind) -> SourcePartView {
    match kind {
        super::screen::SourceKind::Larp => SourcePartView::Larp,
        super::screen::SourceKind::Proton => SourcePartView::Proton,
        super::screen::SourceKind::Umu => SourcePartView::Umu,
        super::screen::SourceKind::Runtime => SourcePartView::Runtime,
        super::screen::SourceKind::Sdl3 => SourcePartView::Sdl3,
        super::screen::SourceKind::D3dCompiler => SourcePartView::D3dcompiler,
        super::screen::SourceKind::Hosts => SourcePartView::Hosts,
    }
}

fn kind_of(view: SourcePartView) -> super::screen::SourceKind {
    match view {
        SourcePartView::Larp => super::screen::SourceKind::Larp,
        SourcePartView::Proton => super::screen::SourceKind::Proton,
        SourcePartView::Umu => super::screen::SourceKind::Umu,
        SourcePartView::Runtime => super::screen::SourceKind::Runtime,
        SourcePartView::Sdl3 => super::screen::SourceKind::Sdl3,
        SourcePartView::D3dcompiler => super::screen::SourceKind::D3dCompiler,
        SourcePartView::Hosts => super::screen::SourceKind::Hosts,
    }
}

/// Calls `report` for what a person does on the Sources page, refusing what cannot be used
/// beside its field first.
pub(super) fn on_event(window: &super::AppWindow, report: &Rc<dyn Fn(Event)>) {
    let view = window.global::<SourcesView<'_>>();
    view.on_add_address({
        let window = window.as_weak();
        let report = Rc::clone(report);
        move |kind, address| {
            let Some(window) = window.upgrade() else {
                return;
            };
            let view = window.global::<SourcesView<'_>>();
            if view.get_locked_note() != "" {
                return;
            }
            let address = address.trim();
            let kind = kind_of(kind);
            let valid = match kind.part() {
                Some(_) => crate::engine::list::is_address(address),
                None => crate::engine::list::is_host_base(address),
            };
            if !valid {
                let refusal = match kind.part() {
                    Some(_) => words::source_refused(&SourceError::Address(String::new())),
                    None => words::source_refused(&SourceError::Host(String::new())),
                };
                view.set_add_refused(refusal.into());
                return;
            }
            view.set_adding(-1);
            view.set_add_text(SharedString::new());
            view.set_add_refused(SharedString::new());
            match kind.part() {
                Some(part) => report(Event::AddSourceAddress(part, address.to_owned())),
                None => report(Event::AddSourceHost(address.to_owned())),
            }
        }
    });
    view.on_remove_address({
        let window = window.as_weak();
        let report = Rc::clone(report);
        move |kind, address| {
            if window
                .upgrade()
                .is_none_or(|window| window.global::<SourcesView<'_>>().get_locked_note() != "")
            {
                return;
            }
            match kind_of(kind).part() {
                Some(part) => report(Event::RemoveSourceAddress(part, address.to_string())),
                None => report(Event::RemoveSourceHost(address.to_string())),
            }
        }
    });
}
