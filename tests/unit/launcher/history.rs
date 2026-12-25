//! What the launcher's worker makes of the Logs page where a test must hold an answer back until the
//! person has gone on, which a window cannot be driven to.

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use tempfile::TempDir;

use super::tests::parts_on;
use super::{Message, Page, Worker, mpsc};
use crate::engine::list::Lists;
use crate::engine::state::Folders;
use crate::engine::update::{Checked, Unanswered, Updates};
use crate::ui::screen::{Choice, LogLines, ReportState, ReportView};

const WAIT: Duration = Duration::from_secs(20);

fn worker(root: &Path) -> (Worker, mpsc::Receiver<Message>) {
    let folders = Folders {
        config: root.join("config"),
        data: root.join("data"),
    };
    let updates = Updates::start(
        Lists::open(&folders.config),
        &folders.config,
        None,
        false,
        |_| {},
    )
    .expect("the update thread");
    let (sender, messages) = mpsc::channel();
    let parts = parts_on(root, folders, updates.into());
    (Worker::new(parts, Box::new(|_| {}), sender), messages)
}

/// Puts a report of `text` in front, as the thread that made it would.
fn put_report(worker: &mut Worker, text: &str) {
    worker.close_report();
    let text: Arc<str> = text.into();
    worker.screen.logs.report.state = ReportState::Ready(Box::new(ReportView {
        text: Arc::clone(&text),
        lines: LogLines::shared(Arc::clone(&text)),
        log_kept: true,
        copied: None,
        saving: false,
        note: None,
    }));
    worker.report_zip = Some(text.as_bytes().to_vec());
}

fn view(worker: &Worker) -> &ReportView {
    let ReportState::Ready(view) = &worker.screen.logs.report.state else {
        unreachable!("a report is in front");
    };
    view
}

fn next_saved(messages: &mpsc::Receiver<Message>) -> Message {
    loop {
        let message = messages.recv_timeout(WAIT).expect("the save's answer");
        if matches!(message, Message::ReportSaved(..)) {
            return message;
        }
    }
}

/// A report stays with the game it was opened for: the save dialog writes that one, whatever the
/// person opened before they answered it, and says so under it alone, and one that is made too late
/// for its page comes up on no other.
#[test]
fn a_report_stays_with_the_game_it_was_opened_for() {
    let folder = TempDir::new().expect("a test folder");
    let (mut worker, messages) = worker(folder.path());
    worker.screen.page = Page::Logs;
    let target = folder.path().join("report.zip");

    // Another game's report stands in front by the time the dialog is answered.
    put_report(&mut worker, "the first game");
    worker.ask_save_report();
    put_report(&mut worker, "the second game");
    worker.chosen(Choice::ReportSave, Ok(Some(target.clone())));
    let Message::ReportSaved(number, saved) = next_saved(&messages) else {
        unreachable!("the save's answer");
    };
    assert_eq!(
        fs::read_to_string(&target).expect("the report"),
        "the first game"
    );
    worker.report_saved(number, saved);
    assert_eq!(
        view(&worker).note,
        None,
        "a note under another game's report"
    );
    assert!(!view(&worker).saving);

    // The page was left meanwhile.
    fs::remove_file(&target).expect("the first save");
    worker.ask_save_report();
    let number = worker.report_open;
    worker.open(Page::Main);
    worker.chosen(Choice::ReportSave, Ok(Some(target.clone())));
    drop(next_saved(&messages));
    assert_eq!(
        fs::read_to_string(&target).expect("the report"),
        "the second game"
    );
    worker.report_opened(number, Some(("late".into(), Vec::new(), true)));
    assert_eq!(worker.screen.logs.report.state, ReportState::None);
}

/// The checked time ages by the minute's tick also after a check that no server answered.
#[test]
fn the_checked_time_ages_after_a_check_that_no_server_answered() {
    let folder = TempDir::new().expect("a test folder");
    let (mut worker, _messages) = worker(folder.path());
    worker.screen.page = Page::Settings(crate::ui::screen::Section::Updates);
    assert!(worker.minute_left().is_none(), "nothing was checked yet");
    worker.update_told(crate::engine::update::Event::Checked(Checked::NoAnswer {
        daily: false,
        hosts: vec![Unanswered {
            host: "https://one.example/".to_owned(),
            detail: "gone".to_owned(),
        }],
    }));
    worker.show();
    assert!(
        worker
            .screen
            .more
            .updates
            .checked
            .as_deref()
            .is_some_and(|text| text.starts_with("Checked ")),
        "{:?}",
        worker.screen.more.updates.checked
    );
    assert!(
        worker.minute_left().is_some(),
        "the checked time never ages"
    );
}
