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
use crate::ui::screen::{LogLines, ReportState, ReportView};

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
        if matches!(message, Message::ReportSaved(..) | Message::Replace(_)) {
            return message;
        }
    }
}

/// Hands the worker how the save under way ended, or the question it asks, and gives that
/// question's number.
fn settle(worker: &mut Worker, messages: &mpsc::Receiver<Message>) -> Option<i32> {
    match next_saved(messages) {
        Message::ReportSaved(number, result) => worker.report_saved(number, result),
        Message::Replace(replacing) => worker.ask_to_replace(*replacing),
        _ => unreachable!("the save's answer"),
    }
    let question = worker.screen.replacing.as_ref();
    question.map(|question| question.number)
}

/// A save at a typed path replaces a file only once the person agreed to lose that very one: one
/// that came in its place since the question is asked about anew. The desktop's own window asked
/// about what lay at the path it gives when it opened, and about nothing that came there since.
#[test]
fn a_save_replaces_the_file_the_person_agreed_to_lose_alone() {
    let folder = TempDir::new().expect("a test folder");
    let (mut worker, messages) = worker(folder.path());
    worker.screen.page = Page::Logs;
    let target = folder.path().join("report.zip");
    let holds = || fs::read_to_string(&target).expect("the file");
    let typed = target.to_str().expect("a plain path");
    put_report(&mut worker, "the report");

    fs::write(&target, "the first file").expect("a file in the way");
    worker.report_place_typed(typed);
    let asked = settle(&mut worker, &messages).expect("a question");
    let question = worker.screen.replacing.as_ref().expect("a question");
    assert_eq!(question.title, "Replace report.zip?");
    assert!(view(&worker).saving);
    worker.answer_replacing(asked, false);
    assert_eq!(
        (worker.screen.replacing.as_ref(), &*holds()),
        (None, "the first file")
    );
    assert!(!view(&worker).saving && view(&worker).note.is_none());

    worker.report_place_typed(typed);
    let asked = settle(&mut worker, &messages).expect("a question");
    fs::write(&target, "another file").expect("a file that came since");
    worker.answer_replacing(asked, true);
    let again = settle(&mut worker, &messages).expect("a question about the other file");
    assert_eq!(&*holds(), "another file");
    // An answer to the question before says nothing about this one.
    worker.answer_replacing(asked, true);
    assert!(worker.screen.replacing.is_some());
    worker.answer_replacing(again, true);
    assert_eq!(settle(&mut worker, &messages), None);
    assert_eq!(&*holds(), "the report");

    put_report(&mut worker, "the next report");
    worker.ask_save_report();
    fs::write(&target, "another program's").expect("a file that came behind the window");
    worker.chosen(worker.choices, Ok(Some(target.clone())));
    let asked = settle(&mut worker, &messages).expect("a question about that file");
    assert_eq!(&*holds(), "another program's");
    worker.answer_replacing(asked, false);

    worker.ask_save_report();
    let window = worker.choosing.as_mut().expect("the window to save in");
    window.opened += Duration::from_secs(30);
    worker.chosen(worker.choices, Ok(Some(target.clone())));
    assert_eq!(settle(&mut worker, &messages), None);
    assert_eq!(&*holds(), "the next report");

    let left = fs::read_dir(folder.path()).expect("the folder");
    let left = left.filter_map(|entry| Some(entry.ok()?.file_name()));
    assert_eq!(
        left.filter(|name| name.to_string_lossy().ends_with(".tmp"))
            .count(),
        0
    );
}

/// Where no window of the desktop opens, a typed `~` is the person's home, and a bare name, which
/// would put the file wherever the launcher was started, is refused in both boxes.
#[test]
fn a_typed_place_is_a_full_path_or_below_home() {
    let folder = TempDir::new().expect("a test folder");
    let (mut worker, messages) = worker(folder.path());
    worker.open_state();
    worker.screen.page = Page::Logs;
    put_report(&mut worker, "the report");

    worker.report_place_typed("report.zip");
    let note = view(&worker).note.as_ref().expect("a refusal");
    assert_eq!((&*note.text, note.failed), ("Enter a full path.", true));
    assert!(!view(&worker).saving);
    worker.export_typed("larp.ini");
    let note = worker.graphics_notice.take().expect("a refusal");
    assert_eq!((&*note.text, note.failed), ("Enter a full path.", true));

    worker.report_place_typed("~/report.zip");
    assert_eq!(settle(&mut worker, &messages), None);
    let saved = fs::read_to_string(folder.path().join("report.zip"));
    assert_eq!(saved.expect("the report"), "the report");
    worker.export_typed("~/larp.ini");
    let result = loop {
        let message = messages.recv_timeout(WAIT).expect("the export's answer");
        if let Message::Exported(_, result) = message {
            break result;
        }
    };
    let saved = result.expect("the export");
    assert_eq!(saved, folder.path().join("larp.ini"));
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
    worker.chosen(worker.choices, Ok(Some(target.clone())));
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
    worker.chosen(worker.choices, Ok(Some(target.clone())));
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
