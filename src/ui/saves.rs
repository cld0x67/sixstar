//! The window passes the request and the receipt it actually showed, never a mutable list index.

use std::rc::Rc;

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use super::screen::Event;
use super::view::printable;
use super::words;
use crate::markup::{AppWindow, BackupView, SavesView, SetCardView};

/// Which set or backup a save-set action is about, by the receipt the card showed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetTarget {
    Shared,
    Own { build: String, identity: String },
    Named(String),
    Backup(String),
}

impl SetTarget {
    /// The target a card's receipt string names, or `None` for a receipt not made here.
    #[must_use]
    pub fn from_receipt(receipt: &str) -> Option<Self> {
        if receipt == "shared" {
            return Some(Self::Shared);
        }
        let (kind, rest) = receipt.split_once(':')?;
        match kind {
            "own" => match rest.split_once(':') {
                Some((build, identity)) => Some(Self::Own {
                    build: build.to_owned(),
                    identity: identity.to_owned(),
                }),
                None => Some(Self::Own {
                    build: rest.to_owned(),
                    identity: String::new(),
                }),
            },
            "named" => Some(Self::Named(rest.to_owned())),
            "backup" => Some(Self::Backup(rest.to_owned())),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveAction {
    Automatic(bool),
    Private(bool),
    Backup,
    Restore(String),
    Refresh,
    Copy(SetTarget),
    Export(SetTarget),
    /// A full path typed for the export whose desktop save window did not open.
    ExportPath(String),
    /// Asks the desktop save window for the export once more.
    ExportDialog,
    /// Turns a named set's name into a box in place.
    RenameStart(SetTarget),
    Rename(SetTarget, String),
    /// Closes the name box, keeping the name it showed.
    CancelNaming(SetTarget),
    /// The person changed the name in the box, clearing a refusal under it.
    NameEdited(SetTarget),
    Delete(SetTarget),
    Use(SetTarget),
    /// The answer to the question the page asked: `true` for the risky one.
    Answer(bool),
    Import,
    ImportFolder,
    /// Opens Save Garage's page in the browser.
    OpenSaveGarage,
    /// A path typed for the import whose desktop window did not open.
    ImportPath(String),
    /// Asks the desktop window for the import once more.
    ImportChoose,
    /// Closes the box to type a path in, keeping what it held.
    CancelTyping,
    /// Waits no longer for the desktop's window that was asked for a path.
    CancelChoosing,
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
    /// When it was made, to the second.
    pub date: String,
    /// How long ago that was, told apart from every other row's.
    pub ago: String,
    pub bytes: u64,
    pub detail: String,
    pub set: String,
    /// What the card does now ("Copying..."), or empty.
    pub work: String,
    /// Why the card's last action was refused, under the card.
    pub problem: String,
    /// "Exported to ...", under the card until the page is left.
    pub done: String,
}

/// One card of the SAVE SETS list, ready to show.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is a fact of its own that the page shows"
)]
pub struct SetCard {
    /// Stable across refreshes: `"shared"`, `"own:<build>"` or `"named:<number>"`.
    pub key: String,
    /// The receipt the engine verifies an action against.
    pub receipt: String,
    pub title: String,
    pub second: String,
    pub in_play: bool,
    pub progress: bool,
    /// What the card does now, in place of its second text, or empty.
    pub work: String,
    /// 0 none, 1 the given name of a new copy or import, 2 renaming.
    pub naming: u8,
    /// A refusal of the name box, under it.
    pub rename_problem: String,
    pub copy: bool,
    pub rename: bool,
    pub export: bool,
    pub delete: bool,
    pub use_right: bool,
    /// Why the card's last action was refused, under the card.
    pub problem: String,
    /// "Exported to ...", under the card until the page is left.
    pub done: String,
}

/// The question the page asks before a delete or a move over progress.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct SaveQuestion {
    pub text: String,
    pub risky_text: String,
    pub risky_name: String,
    /// The card the question was asked from, for the keyboard to return to its button.
    pub card: String,
}

/// The box to type a save-set path in where no desktop window opened.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct PathTyping {
    /// `true` for an export path, `false` for an import path.
    pub export: bool,
    /// Why the box stands there.
    pub why: String,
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
    pub sets: Vec<SetCard>,
    /// What an import is doing, under the heading.
    pub set_work: Box<str>,
    /// Why an import was refused, under the heading.
    pub set_problem: Box<str>,
    pub typing: Option<Box<PathTyping>>,
    pub question: Option<Box<SaveQuestion>>,
    /// The card a copy or import just opened.
    pub open: String,
    /// Counts the cards asked to open, so the same card opens twice.
    pub open_serial: u32,
    /// `rows` and `sets` are what a look at the disk found. They stay so while the page cannot look.
    pub seen: bool,
    /// A window of the desktop was asked for a path and has not answered.
    pub choosing: bool,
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
            sets: Vec::new(),
            set_work: Box::default(),
            set_problem: Box::default(),
            typing: None,
            question: None,
            open: String::new(),
            open_serial: 0,
            seen: false,
            choosing: false,
            notice: None,
            answers: 0,
        }
    }
}

pub(crate) fn size(bytes: u64) -> String {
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
    view.set_can_back_up(page.state == SaveState::Ready && page.progress);
    view.set_missing(page.state == SaveState::Missing);
    view.set_retry(page.state == SaveState::Failed);
    view.set_available(matches!(
        page.state,
        SaveState::Ready | SaveState::Missing | SaveState::ChooseGame
    ));
    view.set_can_change(matches!(page.state, SaveState::Ready | SaveState::Missing));
    view.set_build(printable(&page.build).into());
    view.set_stored(printable(&page.stored.join(", ")).into());
    // What the page says of itself, and whether nothing is wrong with it.
    let (line, calm) = match &page.state {
        SaveState::Unavailable(why) => (why.as_str(), false),
        SaveState::ChooseGame => ("Choose the game folder and exe on Play first.", true),
        SaveState::Playing => ("Saves can't change until the game closes.", true),
        SaveState::Busy => ("Saves can't change while SixStar is busy.", true),
        SaveState::Missing => (
            "Separate saves are missing. Restore a backup or switch to shared saves.",
            false,
        ),
        SaveState::Failed => ("Can't read the saves.", false),
        SaveState::Reading | SaveState::Working | SaveState::Ready => ("", true),
    };
    let notice = page.notice.as_deref();
    view.set_status(notice.unwrap_or(line).into());
    view.set_status_good(notice.is_some_and(words::is_saves_done));
    view.set_status_calm(notice.is_none() && calm);
    // A row that says what it does needs no second sign of it over the page.
    let row_works = !page.set_work.is_empty()
        || page.rows.iter().any(|row| !row.work.is_empty())
        || page.sets.iter().any(|card| !card.work.is_empty());
    let busy = match page.state {
        SaveState::Reading if !row_works => "Checking saves",
        SaveState::Working if !row_works => "Saving",
        _ => "",
    };
    view.set_busy(busy.into());
    let known = matches!(page.state, SaveState::Ready | SaveState::Missing);
    let (no_backups, no_sets) = match &page.state {
        SaveState::Ready | SaveState::Missing if !page.progress => {
            ("Nothing to back up yet", "No other saves")
        }
        // Nobody has looked at the disk, and nobody can now.
        SaveState::Playing if !page.seen => {
            ("Can't be read while playing", "Can't be read while playing")
        }
        SaveState::Busy | SaveState::Failed | SaveState::Unavailable(_) if !page.seen => {
            ("Can't be read now", "Can't be read now")
        }
        SaveState::ChooseGame => ("No game chosen", "No game chosen"),
        SaveState::Reading | SaveState::Working if !page.seen => ("", ""),
        _ => ("No backups yet", "No other saves"),
    };
    view.set_no_backups(no_backups.into());
    let console = no_sets == "No other saves";
    view.set_no_sets(
        if console {
            words::SAVES_FROM_CONSOLE
        } else {
            no_sets
        }
        .into(),
    );
    view.set_no_sets_before(
        if console {
            words::SAVES_FROM_CONSOLE_BEFORE
        } else {
            ""
        }
        .into(),
    );
    view.set_no_sets_link(if console { words::SAVE_GARAGE } else { "" }.into());
    view.set_no_sets_after(
        if console {
            words::SAVES_FROM_CONSOLE_AFTER
        } else {
            ""
        }
        .into(),
    );
    view.set_unread(!known && !page.seen && page.state != SaveState::ChooseGame);
    view.set_choosing(page.choosing);
    let total = if page.rows.is_empty() {
        String::new()
    } else {
        size(
            page.rows
                .iter()
                .fold(0_u64, |sum, row| sum.saturating_add(row.bytes)),
        )
    };
    view.set_total(total.into());
    let views: Vec<BackupView> = page
        .rows
        .iter()
        .map(|row| BackupView {
            id: row.id.as_str().into(),
            date: row.date.as_str().into(),
            ago: row.ago.as_str().into(),
            size: size(row.bytes).into(),
            detail: printable(&row.detail).into(),
            set: printable(&row.set).into(),
            work: printable(&row.work).into(),
            problem: printable(&row.problem).into(),
            done: printable(&row.done).into(),
        })
        .collect();
    let signature = signature(&views);
    show_rows(&view, views);
    // The name box's text is set before its card is made, so the box opens with it selected.
    let naming = page.sets.iter().find(|card| card.naming != 0);
    let (key, name, mode) = naming.map_or(("", "", 0), |card| {
        (card.key.as_str(), card.title.as_str(), card.naming)
    });
    if view.get_naming_key().as_str() != key
        || view.get_naming_name().as_str() != name
        || view.get_naming_mode() != i32::from(mode)
    {
        view.set_naming_draft(name.into());
    }
    view.set_naming_key(key.into());
    view.set_naming_name(name.into());
    view.set_naming_mode(i32::from(mode));
    let cards: Vec<SetCardView> = page
        .sets
        .iter()
        .map(|card| SetCardView {
            key: card.key.as_str().into(),
            receipt: card.receipt.as_str().into(),
            title: printable(&card.title).into(),
            second: printable(&card.second).into(),
            in_play: card.in_play,
            progress: card.progress,
            work: printable(&card.work).into(),
            naming: i32::from(card.naming),
            rename_problem: printable(&card.rename_problem).into(),
            copy: card.copy,
            rename: card.rename,
            export: card.export,
            delete: card.delete,
            use_right: card.use_right,
            problem: printable(&card.problem).into(),
            done: printable(&card.done).into(),
        })
        .collect();
    view.set_has_others(cards.iter().any(|card| !card.in_play));
    let current = cards.iter().find(|card| card.in_play).cloned();
    view.set_current(current.unwrap_or_else(|| SetCardView {
        title: if page.private {
            slint::format!("{} saves", printable(&page.build))
        } else {
            words::SHARED_SAVES.into()
        },
        ..SetCardView::default()
    }));
    show_cards(&view, cards);
    let asked = view.get_asked_card();
    let listed = page.sets.iter().any(|card| card.key == asked.as_str())
        || page
            .rows
            .iter()
            .any(|row| asked.strip_prefix("backup:") == Some(row.id.as_str()));
    // While the page reads its lists anew they are empty for a moment, and nothing is gone.
    view.set_asked_gone(!asked.is_empty() && known && !listed);
    view.set_sets_work(printable(&page.set_work).into());
    view.set_sets_problem(printable(&page.set_problem).into());
    match &page.typing {
        Some(typing) => {
            view.set_typing(true);
            view.set_typing_export(typing.export);
            view.set_typing_why(printable(&typing.why).into());
        }
        None => {
            view.set_typing(false);
            view.set_typing_export(false);
            view.set_typing_why("".into());
        }
    }
    match &page.question {
        Some(question) => {
            // Its first sentence asks, and a name in it can hold a question mark of its own.
            let text = printable(&question.text);
            let (title, body) = match text.rsplit_once("? ") {
                Some((title, body)) => (slint::format!("{title}?"), body),
                None => (SharedString::from(&*text), ""),
            };
            view.set_question(title);
            view.set_question_text(body.into());
            view.set_question_risky_text(question.risky_text.as_str().into());
            view.set_question_risky_name(question.risky_name.as_str().into());
            view.set_question_card(question.card.as_str().into());
            // The act of the card whose press led to it, as the page names its acts.
            let act = match question.risky_name.as_str() {
                "Delete" => "delete",
                "Use" => "use",
                "Replace" => "export",
                _ => "",
            };
            view.set_question_act(act.into());
        }
        None => {
            view.set_question("".into());
            view.set_question_text("".into());
            view.set_question_risky_text("".into());
            view.set_question_risky_name("".into());
            view.set_question_card("".into());
            view.set_question_act("".into());
        }
    }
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

/// As [`show_rows`], for the cards of the save sets list, by their stable keys.
fn show_cards(view: &SavesView<'_>, cards: Vec<SetCardView>) {
    let shown = view.get_sets();
    let Some(shown) = shown.as_any().downcast_ref::<VecModel<SetCardView>>() else {
        view.set_sets(ModelRc::new(VecModel::from(cards)));
        return;
    };
    for index in (0..shown.row_count()).rev() {
        let gone = |old: SetCardView| cards.iter().all(|card| card.key != old.key);
        if shown.row_data(index).is_some_and(gone) {
            shown.remove(index);
        }
    }
    let count = cards.len();
    for (index, card) in cards.into_iter().enumerate() {
        match shown.iter().skip(index).position(|old| old.key == card.key) {
            Some(0) if shown.row_data(index).as_ref() == Some(&card) => {}
            Some(0) => shown.set_row_data(index, card),
            Some(further) => {
                shown.remove(index + further);
                shown.insert(index, card);
            }
            None => shown.insert(index, card),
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
            view.work.as_str(),
            view.problem.as_str(),
            view.done.as_str(),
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
    let card_action = {
        let report = Rc::clone(report);
        move |request: SharedString, kind: SharedString, receipt: SharedString| {
            let Ok(number) = request.parse() else {
                return;
            };
            let Some(target) = SetTarget::from_receipt(receipt.as_str()) else {
                return;
            };
            let action = match kind.as_str() {
                "copy" => SaveAction::Copy(target),
                "export" => SaveAction::Export(target),
                "delete" => SaveAction::Delete(target),
                "use" => SaveAction::Use(target),
                "rename" => SaveAction::RenameStart(target),
                _ => return,
            };
            report(Event::Saves(number, action));
        }
    };
    view.on_card_action(card_action);
    let card_rename = {
        let report = Rc::clone(report);
        move |request: SharedString, receipt: SharedString, name: SharedString| {
            let Ok(number) = request.parse() else {
                return;
            };
            let Some(target) = SetTarget::from_receipt(receipt.as_str()) else {
                return;
            };
            report(Event::Saves(
                number,
                SaveAction::Rename(target, name.to_string()),
            ));
        }
    };
    view.on_card_rename(card_rename);
    let card_cancel = {
        let report = Rc::clone(report);
        move |request: SharedString, receipt: SharedString| {
            let Ok(number) = request.parse() else {
                return;
            };
            let Some(target) = SetTarget::from_receipt(receipt.as_str()) else {
                return;
            };
            report(Event::Saves(number, SaveAction::CancelNaming(target)));
        }
    };
    view.on_card_cancel(card_cancel);
    let card_edited = {
        let report = Rc::clone(report);
        move |request: SharedString, receipt: SharedString| {
            let Ok(number) = request.parse() else {
                return;
            };
            let Some(target) = SetTarget::from_receipt(receipt.as_str()) else {
                return;
            };
            report(Event::Saves(number, SaveAction::NameEdited(target)));
        }
    };
    view.on_card_edited(card_edited);
    let answer = {
        let report = Rc::clone(report);
        move |request: SharedString, risky: bool| {
            if let Ok(number) = request.parse() {
                report(Event::Saves(number, SaveAction::Answer(risky)));
            }
        }
    };
    view.on_answer_question(answer);
    let import_file = send();
    view.on_import_file(move |request| import_file(request, SaveAction::Import));
    let import_folder = send();
    view.on_import_folder(move |request| import_folder(request, SaveAction::ImportFolder));
    let open_garage = send();
    view.on_open_save_garage(move |request| open_garage(request, SaveAction::OpenSaveGarage));
    let import_path = send();
    view.on_import_path(move |request, text| {
        import_path(request, SaveAction::ImportPath(text.to_string()));
    });
    let import_choose = send();
    view.on_import_choose(move |request| import_choose(request, SaveAction::ImportChoose));
    let export_path = send();
    view.on_export_path(move |request, text| {
        export_path(request, SaveAction::ExportPath(text.to_string()));
    });
    let export_choose = send();
    view.on_export_choose(move |request| export_choose(request, SaveAction::ExportDialog));
    let cancel_typing = send();
    view.on_cancel_typing(move |request| cancel_typing(request, SaveAction::CancelTyping));
    let cancel_choosing = send();
    view.on_cancel_choosing(move |request| cancel_choosing(request, SaveAction::CancelChoosing));
}

#[cfg(test)]
mod tests {
    use super::{SetTarget, size};

    #[test]
    fn nonempty_backups_never_round_down_to_zero() {
        assert_eq!(
            [0, 1, 1023, 1024, 1536, 1 << 20, 1 << 30].map(size),
            [
                "0 B", "1 B", "1023 B", "1.0 KB", "1.5 KB", "1.0 MB", "1.0 GB"
            ]
        );
    }

    #[test]
    fn a_receipt_names_the_set_it_was_made_for() {
        assert_eq!(SetTarget::from_receipt("shared"), Some(SetTarget::Shared));
        assert_eq!(
            SetTarget::from_receipt("own:larp:abc"),
            Some(SetTarget::Own {
                build: "larp".into(),
                identity: "abc".into()
            })
        );
        assert_eq!(
            SetTarget::from_receipt("own::abc"),
            Some(SetTarget::Own {
                build: String::new(),
                identity: "abc".into()
            })
        );
        assert_eq!(
            SetTarget::from_receipt("named:abcd"),
            Some(SetTarget::Named("abcd".into()))
        );
        assert_eq!(
            SetTarget::from_receipt("backup:abcd"),
            Some(SetTarget::Backup("abcd".into()))
        );
        assert_eq!(SetTarget::from_receipt("elsewhere"), None);
        assert_eq!(SetTarget::from_receipt(""), None);
    }
}
