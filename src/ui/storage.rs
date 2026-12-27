//! Shows the Storage page and turns what a person does on it into [`Event`]s.

use std::rc::Rc;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::screen::{Event, Screen, StorageClear, StorageKind, StoragePage, StoragePart};
use super::view::{printable, replace};
use super::words;
use crate::markup::{
    StorageBuildView, StorageKindView, StorageNote, StorageRowView, StorageSegment, StorageView,
};

/// Shows the Storage page of `screen`.
pub(super) fn display(window: &super::AppWindow, screen: &Screen) {
    let view = window.global::<StorageView<'_>>();
    let page = &screen.storage;
    // The parts this system has: the bar and the sum cover the same rows the page lists.
    let kinds = StorageKind::for_platform(screen.platform);
    let shown: Vec<&StoragePart> = page
        .parts
        .iter()
        .filter(|part| kinds.contains(&part.part))
        .collect();
    let total = shown
        .iter()
        .filter_map(|part| part.bytes)
        .fold(0_u64, u64::saturating_add);
    let known = shown.iter().any(|part| part.bytes.is_some());
    view.set_total(
        if known {
            words::storage_total(shown.iter().filter_map(|part| part.bytes))
        } else {
            "…".to_owned()
        }
        .into(),
    );
    view.set_counting(page.counting);
    let rows: Vec<StorageRowView> = shown.iter().map(|part| row_view(part, page)).collect();
    replace(&view.get_rows(), rows, |model| view.set_rows(model));
    let segments: Vec<StorageSegment> = shown
        .iter()
        .filter_map(|part| {
            let bytes = part.bytes.filter(|&bytes| bytes > 0)?;
            let share = bytes as f64 * 1_000_000.0 / total.max(1) as f64;
            Some(StorageSegment {
                kind: kind_view(part.part),
                stretch: share.max(1.0) as f32,
            })
        })
        .collect();
    replace(&view.get_segments(), segments, |model| {
        view.set_segments(model);
    });
    let lines: Vec<StorageNote> = page
        .lines
        .iter()
        .map(|line| StorageNote {
            text: printable(&line.text).into(),
            error: line.error,
        })
        .collect();
    replace(&view.get_lines(), lines, |model| view.set_lines(model));
    view.set_blocked(
        page.blocked
            .as_deref()
            .map_or_else(SharedString::new, |blocked| printable(blocked).into()),
    );
}

fn row_view(part: &StoragePart, page: &StoragePage) -> StorageRowView {
    let kind = part.part;
    let clearing = page.clearing.is_some_and(|clear| clear.part() == kind);
    let size = if clearing {
        words::STORAGE_CLEARING.to_owned()
    } else {
        match part.bytes {
            Some(bytes) => words::storage_size(bytes),
            None => "…".to_owned(),
        }
    };
    let clear = clear_of(kind);
    let holds = part.bytes.is_some_and(|bytes| bytes > 0);
    let clearable = clear.is_some() && !page.counting && holds;
    let clear_enabled = clearable && page.clearing.is_none() && page.blocked.is_none();
    let (ask_title, ask_text, ask_name) = match (clear, part.bytes) {
        (Some(kind), Some(bytes)) if bytes > 0 => {
            let (title, text, name) = words::storage_ask(kind, bytes);
            (title, text, name)
        }
        _ => (String::new(), String::new(), String::new()),
    };
    let (name, tip) = words::storage_part(kind);
    // One build that is all there is says nothing its part has not said.
    let several = part.builds.len() > 1
        || part.builds.iter().any(|build| {
            Some(words::storage_size(build.bytes)) != part.bytes.map(words::storage_size)
        });
    StorageRowView {
        kind: kind_view(kind),
        name: name.into(),
        tip: tip.into(),
        clear_tip: clear.map_or("", words::storage_clear_tip).into(),
        size: size.into(),
        clearable,
        clear_enabled,
        clearing,
        openable: part.openable,
        builds: ModelRc::new(VecModel::from(
            part.builds
                .iter()
                .filter(|_| several)
                .map(|build| StorageBuildView {
                    name: printable(&build.name).into(),
                    size: words::storage_size(build.bytes).into(),
                })
                .collect::<Vec<StorageBuildView>>(),
        )),
        ask_title: ask_title.into(),
        ask_text: ask_text.into(),
        ask_name: ask_name.into(),
    }
}

fn kind_view(kind: StorageKind) -> StorageKindView {
    match kind {
        StorageKind::GameData => StorageKindView::GameData,
        StorageKind::Proton => StorageKindView::Proton,
        StorageKind::WindowsFolder => StorageKindView::WindowsFolder,
        StorageKind::ShaderCache => StorageKindView::ShaderCache,
        StorageKind::DownloadedUpdates => StorageKindView::DownloadedUpdates,
        StorageKind::Logs => StorageKindView::Logs,
    }
}

fn kind_of(view: StorageKindView) -> StorageKind {
    match view {
        StorageKindView::GameData => StorageKind::GameData,
        StorageKindView::Proton => StorageKind::Proton,
        StorageKindView::WindowsFolder => StorageKind::WindowsFolder,
        StorageKindView::ShaderCache => StorageKind::ShaderCache,
        StorageKindView::DownloadedUpdates => StorageKind::DownloadedUpdates,
        StorageKindView::Logs => StorageKind::Logs,
    }
}

fn clear_of(kind: StorageKind) -> Option<StorageClear> {
    match kind {
        StorageKind::ShaderCache => Some(StorageClear::ShaderCache),
        StorageKind::DownloadedUpdates => Some(StorageClear::DownloadedUpdates),
        StorageKind::Logs => Some(StorageClear::Logs),
        StorageKind::GameData | StorageKind::Proton | StorageKind::WindowsFolder => None,
    }
}

/// Calls `report` for everything a person does on the Storage page.
pub(super) fn on_event(window: &super::AppWindow, report: &Rc<dyn Fn(Event)>) {
    let view = window.global::<StorageView<'_>>();
    view.on_open({
        let report = Rc::clone(report);
        move |kind| report(Event::OpenStorage(kind_of(kind)))
    });
    view.on_clear({
        let report = Rc::clone(report);
        move |kind| {
            if let Some(clear) = clear_of(kind_of(kind)) {
                report(Event::ClearStorage(clear));
            }
        }
    });
}
