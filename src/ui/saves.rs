//! The window passes the request and the receipt it actually showed, never a mutable list index.

use std::rc::Rc;

use slint::{ComponentHandle, SharedString};

use super::screen::Event;
use super::view::{printable, replace};
use crate::markup::{AppWindow, BackupView, SavesView};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveAction {
    Automatic(bool),
    Private(bool),
    Backup,
    Restore(String),
    Refresh,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SaveState {
    #[default]
    ChooseGame,
    Reading,
    Ready,
    Missing,
    Working,
    Failed,
    Playing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackupRow {
    pub id: String,
    pub date: String,
    pub bytes: u64,
    pub detail: String,
    pub set: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavesPage {
    pub request: u64,
    pub state: SaveState,
    pub automatic: bool,
    pub private: bool,
    pub build: String,
    pub stored: Vec<String>,
    pub rows: Vec<BackupRow>,
    pub notice: Option<String>,
}

impl Default for SavesPage {
    fn default() -> Self {
        Self {
            request: 0,
            state: SaveState::ChooseGame,
            automatic: true,
            private: false,
            build: super::words::OFFICIAL_BUILD.into(),
            stored: Vec::new(),
            rows: Vec::new(),
            notice: None,
        }
    }
}

fn size(bytes: u64) -> String {
    // PLACEHOLDER(copy): backup sizes, including files smaller than one kilobyte.
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let (unit, label) = if bytes < 1 << 20 {
        (1024, "KB")
    } else if bytes < 1 << 30 {
        (1 << 20, "MB")
    } else {
        (1 << 30, "GB")
    };
    format!("{}.{} {label}", bytes / unit, bytes % unit * 10 / unit)
}

pub(super) fn display(window: &AppWindow, page: &SavesPage) {
    let view = window.global::<SavesView<'_>>();
    view.set_request(page.request.to_string().into());
    if view.get_asking() {
        let chosen = view.get_chosen();
        view.set_listed(page.rows.iter().any(|row| row.id == chosen.id.as_str()));
    }
    view.set_automatic(page.automatic);
    view.set_private_set(page.private);
    view.set_ready(page.state == SaveState::Ready);
    view.set_missing(page.state == SaveState::Missing);
    view.set_retry(page.state == SaveState::Failed);
    view.set_available(matches!(
        page.state,
        SaveState::Ready | SaveState::Missing | SaveState::ChooseGame
    ));
    view.set_build(printable(&page.build).into());
    view.set_stored(printable(&page.stored.join(", ")).into());
    // PLACEHOLDER(copy): the state of this folder and how to recover.
    let line = match page.state {
        SaveState::ChooseGame => "Choose the game folder and exe on Play first.",
        SaveState::Reading => "Checking saves...",
        SaveState::Working => "Saving...",
        SaveState::Playing => "Save changes are unavailable until the game closes.",
        SaveState::Missing => {
            "Separate saves are missing. Restore a backup or switch to shared saves."
        }
        SaveState::Failed => "Can't read the saves.",
        SaveState::Ready if page.private => "This build uses separate saves.",
        SaveState::Ready => "Builds share progress by default.",
    };
    view.set_status(page.notice.as_deref().unwrap_or(line).into());
    let bytes = page
        .rows
        .iter()
        .fold(0_u64, |sum, row| sum.saturating_add(row.bytes));
    // PLACEHOLDER(copy): number and total size of the backups.
    let count = page.rows.len();
    let noun = if count == 1 { "backup" } else { "backups" };
    let total = match page.state {
        SaveState::Ready | SaveState::Missing => format!("{count} {noun}  /  {}", size(bytes)),
        _ => String::new(),
    };
    view.set_total(total.into());
    replace(
        &view.get_rows(),
        page.rows
            .iter()
            .map(|row| BackupView {
                id: row.id.as_str().into(),
                date: row.date.as_str().into(),
                size: size(row.bytes).into(),
                detail: printable(&row.detail).into(),
                set: printable(&row.set).into(),
            })
            .collect(),
        |rows| view.set_rows(rows),
    );
}

pub(super) fn on_event(window: &AppWindow, report: &Rc<dyn Fn(Event)>) {
    let view = window.global::<SavesView<'_>>();
    let send = || {
        let report = Rc::clone(report);
        move |request: SharedString, action| {
            if let Ok(number) = request.parse() {
                report(Event::Saves(number, action));
            }
        }
    };
    let automatic = send();
    view.on_change_automatic(move |request, on| automatic(request, SaveAction::Automatic(on)));
    let private = send();
    view.on_change_private(move |request, on| private(request, SaveAction::Private(on)));
    let restore = send();
    view.on_restore(move |request, id| restore(request, SaveAction::Restore(id.to_string())));
    let backup = send();
    view.on_backup(move |request| backup(request, SaveAction::Backup));
    let refresh = send();
    view.on_refresh(move |request| refresh(request, SaveAction::Refresh));
}

#[cfg(test)]
mod tests {
    use super::size;

    #[test]
    fn nonempty_backups_never_round_down_to_zero() {
        assert_eq!(
            [0, 1, 1023, 1024, 1536, 1 << 20, 1 << 30].map(size),
            [
                "0 B", "1 B", "1023 B", "1.0 KB", "1.5 KB", "1.0 MB", "1.0 GB"
            ]
        );
    }
}
