//! A look stopped at its deadline says so on the card and in the list, and its save goes to the
//! Saves page with that reason.

use std::path::{Path, PathBuf};
use std::sync::mpsc;

#[cfg(windows)]
use super::mod_windows_tests::parts_with_a_game;
#[cfg(target_os = "linux")]
use super::open_updates;
#[cfg(target_os = "linux")]
use super::tests::{home_folders, parts_on};
use super::{Worker, test_day};
use crate::engine::move_in::{List, Outcome, Place, Program, SaveResult, SaveRow, SaveState};

fn worker_at(root: &Path) -> Worker {
    #[cfg(target_os = "linux")]
    let mut parts = {
        let (folders, settings) = home_folders(root);
        let updates = open_updates(&folders, &settings, |_| {})
            .expect("the updates of the test's own folders");
        parts_on(root, folders, updates)
    };
    #[cfg(windows)]
    let mut parts = parts_with_a_game(root);
    parts.clock = test_day;
    let (sender, _receiver) = mpsc::channel();
    Worker::new(parts, Box::new(|_| {}), sender)
}

fn cut_list() -> List {
    List {
        places: vec![Place {
            name: "larp".to_owned(),
            program: Program::Larp,
            data: PathBuf::from("/nonexistent"),
            port: None,
            title: PathBuf::from("/nonexistent"),
            title_id: 0x7952_987A,
        }],
        game: None,
        saves: vec![SaveRow {
            place: 0,
            name: "larp".to_owned(),
            saves: PathBuf::from("/nonexistent/saves"),
            storage: None,
            title: 0x7952_987A,
            seconds: Some(1_700_000_000),
            bytes: 4,
            checked: true,
            gray: None,
        }],
        settings: None,
        mods: Vec::new(),
        left_out: 0,
        cut: true,
    }
}

#[test]
fn a_cut_look_says_so_on_the_card_and_in_the_list() {
    let dir = tempfile::tempdir().unwrap();
    let mut worker = worker_at(dir.path());
    let list = cut_list();
    worker.screen.move_in.list = Some(crate::ui::MoveInList::default());
    worker.move_in_looked(0, list.clone());
    let card = worker.screen.move_in.offer.clone().expect("the card");
    assert_eq!(card.line, "Found larp");
    assert_eq!(card.summary, crate::ui::words::MOVE_IN_CUT);
    let shown = worker.screen.move_in.list.clone().expect("the list");
    assert_eq!(shown.note, crate::ui::words::MOVE_IN_CUT);
    assert!(!shown.rows.is_empty(), "the save row stands");

    let outcome = Outcome {
        game: false,
        saves: vec![SaveResult {
            name: "larp".to_owned(),
            set: Some("From larp".to_owned()),
            result: Ok(SaveState::OnPage),
        }],
        settings: None,
        mods: Vec::new(),
        left_out: 0,
        cancelled: false,
        refused: None,
    };
    let result = super::move_in::move_in_result(&outcome, Some(&list), None, test_day());
    assert_eq!(
        result.notes.first().map(String::as_str),
        Some(crate::ui::words::MOVE_IN_CUT)
    );
}
