//! How a game ran, summed up from its own log alone.

use std::fs;
use std::time::{Duration, Instant};

use sixstar::engine::watch::{Ended, Summary, Watch};

use crate::{append, log};

/// larp's frame-rate line of 5 s, written this many seconds after nine.
fn rate(second: u32, fps: &str, draws: u32) -> String {
    format!(
        "2026-12-14T09:00:{second:02}.000000Z  INFO larp_gpu::host: {fps} fps, 16.7 ms/frame \
         (1.0 ms), {draws} draws/frame; dropped per frame: 0\n"
    )
}

fn memory(used: u32) -> String {
    format!(
        "2026-12-14T09:00:05.000000Z  INFO larp_gpu::host: card memory, the system's count: the \
         card's own in use {used} MB of a budget of 20000 MB, 1\n"
    )
}

/// The summary at the end of a game whose log grows by `pieces`, with a look after each.
fn ran(pieces: &[String]) -> Option<Summary> {
    let (_folder, log) = log();
    let mut watch = Watch::new(log.clone(), Instant::now());
    for piece in pieces {
        append(&log, piece);
        watch.poll(Instant::now(), Duration::ZERO);
    }
    watch.end_measured(Ended::Stopped).1
}

/// 10 s in the world at 60 and 40 frames a second; the line that begins the world counts nothing,
/// and the last line counts without its line end.
#[test]
fn a_game_is_summed_up_from_the_world_on() {
    let last = rate(10, "40.0", 700);
    let pieces = [
        rate(0, "61.0", 500),
        memory(4000),
        rate(5, "60.0", 610),
        memory(3000),
        last.trim_end().to_owned(),
    ];
    let summary = ran(&pieces).expect("a summary");
    assert_eq!(
        (summary.average, summary.lowest, summary.video_memory),
        (50.0, 40.0, Some(4000))
    );
}

/// The title draws a few dozen: a game that ended there, one whose log holds no frame rate and one
/// that ended with its first frame of the world have nothing to say.
#[test]
fn a_game_that_never_ran_in_its_world_has_no_summary() {
    for (what, pieces) in [
        ("no log", vec![]),
        ("no frame rate", vec![memory(4000)]),
        (
            "the title alone",
            vec![rate(0, "60.0", 499), rate(5, "60.0", 60)],
        ),
        ("the first frame alone", vec![rate(0, "60.0", 500)]),
    ] {
        assert_eq!(ran(&pieces), None, "{what}");
    }
}

/// A log cut short, or another one in its place, takes the numbers of what it held before with it.
#[test]
fn a_cut_log_keeps_no_numbers_of_what_it_held_before() {
    let before = [rate(0, "61.0", 600), rate(5, "20.0", 600), memory(9000)].concat();
    let world = [rate(0, "61.0", 600), rate(5, "60.0", 600)].concat();
    for (after, wanted) in [("larp starts\n", None), (world.as_str(), Some(60.0))] {
        let (_folder, log) = log();
        let mut watch = Watch::new(log.clone(), Instant::now());
        append(&log, &before);
        watch.poll(Instant::now(), Duration::ZERO);
        assert!(watch.in_the_world());
        fs::write(&log, after).expect("cut the log short");
        watch.poll(Instant::now(), Duration::ZERO);
        let ran = watch.end_measured(Ended::Stopped).1;
        assert_eq!(ran.as_ref().map(|ran| ran.lowest), wanted, "{after}");
        assert_eq!(ran.and_then(|ran| ran.video_memory), None, "{after}");
    }
}
