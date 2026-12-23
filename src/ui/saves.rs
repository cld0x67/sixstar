//! The window passes the request and the receipt it actually showed, never a mutable list index.

use std::rc::Rc;

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use super::screen::Event;
use super::view::printable;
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
    /// A game is being prepared, or a reset or winecfg runs: no game runs yet.
    Busy,
    /// The data folder cannot be used now, in the sentence that says why beside Play.
    Unavailable(String),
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
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is a fact of its own that the page shows"
)]
pub struct SavesPage {
    pub request: u64,
    pub state: SaveState,
    /// A saves read is running now (not just a page waiting for its first look).
    pub reading: bool,
    pub automatic: bool,
    pub private: bool,
    pub build: String,
    pub stored: Vec<String>,
    /// The save set in use holds progress. Counts once the state is [`SaveState::Ready`].
    pub progress: bool,
    pub rows: Vec<BackupRow>,
    pub notice: Option<String>,
    /// Counts the answers to what the person pressed, each of which the page brings into view.
    pub answers: i32,
}

impl Default for SavesPage {
    fn default() -> Self {
        Self {
            request: 0,
            state: SaveState::ChooseGame,
            reading: false,
            automatic: true,
            private: false,
            build: super::words::OFFICIAL_BUILD.into(),
            stored: Vec::new(),
            progress: false,
            rows: Vec::new(),
            notice: None,
            answers: 0,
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
    let line = match &page.state {
        SaveState::Unavailable(why) => why.as_str(),
        SaveState::ChooseGame => "Choose the game folder and exe on Play first.",
        SaveState::Reading => "Checking saves...",
        SaveState::Working => "Saving...",
        SaveState::Playing => "Save changes are unavailable until the game closes.",
        SaveState::Busy => "Save changes are unavailable while SixStar is busy.",
        SaveState::Missing => {
            "Separate saves are missing. Restore a backup or switch to shared saves."
        }
        SaveState::Failed => "Can't read the saves.",
        SaveState::Ready if page.private => "This build uses separate saves.",
        SaveState::Ready => "Builds share progress by default.",
    };
    view.set_status(page.notice.as_deref().unwrap_or(line).into());
    // PLACEHOLDER(copy): no completed backup, and when the first one comes.
    let no_backups = match (page.progress, page.automatic) {
        (false, _) => "No backups yet. Save in the game first.",
        (true, true) => "No backups yet. The first one comes after your next game.",
        (true, false) => "No backups yet.",
    };
    view.set_no_backups(no_backups.into());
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
    let views: Vec<BackupView> = page
        .rows
        .iter()
        .map(|row| BackupView {
            id: row.id.as_str().into(),
            date: row.date.as_str().into(),
            size: size(row.bytes).into(),
            detail: printable(&row.detail).into(),
            set: printable(&row.set).into(),
        })
        .collect();
    let signature = signature(&views);
    show_rows(&view, views);
    view.set_answers(page.answers);
    view.set_rows_signature(signature.clone().into());
    if view.get_asking() {
        let chosen = view.get_chosen();
        let listed = page.rows.iter().any(|row| row.id == chosen.id.as_str());
        view.set_listed(listed);
        if listed && view.get_asked_signature().as_str() == signature {
            view.set_asked(page.request.to_string().into());
        }
        // A reset for a different title, build or folder leaves no receipt for the question.
        if !listed && page.rows.is_empty() && page.state != SaveState::Missing {
            view.set_asking(false);
        }
    }
}

/// Brings the list to `rows` by the receipts that came and went. One that stays keeps its row, and
/// with it the keyboard on its button: a list made anew would take that away.
fn show_rows(view: &SavesView<'_>, rows: Vec<BackupView>) {
    let shown = view.get_rows();
    let Some(shown) = shown.as_any().downcast_ref::<VecModel<BackupView>>() else {
        view.set_rows(ModelRc::new(VecModel::from(rows)));
        return;
    };
    for index in (0..shown.row_count()).rev() {
        let gone = |old: BackupView| rows.iter().all(|row| row.id != old.id);
        if shown.row_data(index).is_some_and(gone) {
            shown.remove(index);
        }
    }
    let count = rows.len();
    for (index, row) in rows.into_iter().enumerate() {
        match shown.iter().skip(index).position(|old| old.id == row.id) {
            Some(0) if shown.row_data(index).as_ref() == Some(&row) => {}
            Some(0) => shown.set_row_data(index, row),
            Some(further) => {
                shown.remove(index + further);
                shown.insert(index, row);
            }
            None => shown.insert(index, row),
        }
    }
    while shown.row_count() > count {
        shown.remove(count);
    }
}

/// The list a question asks about: order and every field a row shows, length-prefixed.
fn signature(views: &[BackupView]) -> String {
    use std::fmt::Write as _;
    let mut signature = String::new();
    for view in views {
        for field in [
            view.id.as_str(),
            view.date.as_str(),
            view.size.as_str(),
            view.detail.as_str(),
            view.set.as_str(),
        ] {
            write!(signature, "{}:{field}", field.len()).expect("writing to a string");
        }
        signature.push(';');
    }
    signature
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
