//! Logs that are hard to read: missing, cut, coloured, not text, one huge line.

use std::fs::{self, File};
use std::io::ErrorKind;
use std::time::{Duration, Instant};

use sixstar::engine::watch::{Ended, Shaders, Status, Watch};

use crate::larp::{being_made, exited, presenting, queued};
use crate::{append, log};

const BY_ITSELF: Ended = Ended::ByItself { code: Some(0) };

#[test]
fn a_log_that_is_not_there_yet_is_read_once_it_comes() {
    let (_folder, log) = log();
    let now = Instant::now();
    let mut watch = Watch::new(log.clone(), now);
    assert_eq!(watch.poll(now, Duration::ZERO), Status::default());
    append(&log, presenting().raw);
    assert_eq!(
        watch.poll(now, Duration::ZERO),
        Status {
            pictures: true,
            ..Status::default()
        }
    );
}

#[test]
fn a_folder_in_the_log_s_place_is_named_and_the_log_after_it_read() {
    let (_folder, log) = log();
    let now = Instant::now();
    let mut watch = Watch::new(log.clone(), now);
    fs::create_dir_all(&log).unwrap();
    assert_eq!(
        watch.poll(now, Duration::ZERO).unreadable,
        Some(ErrorKind::IsADirectory)
    );
    fs::remove_dir(&log).unwrap();
    append(&log, presenting().raw);
    assert_eq!(
        watch.poll(now, Duration::ZERO),
        Status {
            pictures: true,
            ..Status::default()
        }
    );
}

#[test]
fn a_log_cut_to_zero_is_read_again_from_its_start() {
    let (_folder, log) = log();
    let now = Instant::now();
    let mut watch = Watch::new(log.clone(), now);
    let before = [
        queued(93_535, 93_535),
        being_made(90_000),
        being_made(80_000),
    ];
    for line in &before {
        append(&log, &line.raw);
    }
    assert_eq!(
        watch.poll(now, Duration::ZERO).shaders,
        Some(Shaders {
            left: 80_000,
            all: Some(93_535)
        })
    );
    File::create(&log).unwrap();
    let after = [being_made(7), exited(0)];
    append(&log, &after[0].raw);
    assert_eq!(
        watch.poll(now, Duration::ZERO).shaders,
        Some(Shaders {
            left: 7,
            all: Some(93_535)
        })
    );
    append(&log, &after[1].raw);
    let wanted: Vec<String> = before
        .iter()
        .chain(&after)
        .map(|line| line.plain.clone())
        .collect();
    assert_eq!(watch.end(BY_ITSELF).last_lines, wanted);
}

#[test]
fn a_log_replaced_by_another_file_is_read_again_from_its_start() {
    let (_folder, log) = log();
    let now = Instant::now();
    let mut watch = Watch::new(log.clone(), now);
    append(&log, &queued(93_535, 93_535).raw);
    assert_eq!(
        watch.poll(now, Duration::ZERO).shaders,
        Some(Shaders {
            left: 93_535,
            all: Some(93_535)
        })
    );

    let replacement = log.with_file_name("replacement.log");
    append(&replacement, &queued(50, 50).raw);
    append(&replacement, &presenting().raw);
    append(&replacement, &being_made(7).raw);
    // The count rose from 7 to 8: the title queued one more, so the total grows with it.
    append(&replacement, &being_made(8).raw);
    let before = fs::metadata(&log).unwrap().len();
    let after = fs::metadata(&replacement).unwrap().len();
    assert!(
        after > before,
        "the replacement {after} is longer than {before}"
    );
    fs::rename(&replacement, &log).unwrap();
    assert_eq!(
        watch.poll(now, Duration::ZERO),
        Status {
            shaders: Some(Shaders {
                left: 8,
                all: Some(51)
            }),
            pictures: true,
            ..Status::default()
        }
    );
}

#[test]
fn colours_and_bytes_that_are_not_text_leave_readable_lines() {
    let (_folder, log) = log();
    let watch = Watch::new(log.clone(), Instant::now());
    let coloured = presenting();
    append(&log, &coloured.raw);
    append(&log, b"caf\xe9 \xff\xfe and on\n");
    append(&log, "\x1b]0;a window title\x07after a title\r\n");
    append(
        &log,
        "\x1b[1;38;5;196mbold red\x1b[0m\tand a tab \x1b(B\x1b7saved\x08\n",
    );
    append(&log, "a cut escape at the end \x1b[3");
    let ending = watch.end(BY_ITSELF);
    assert_eq!(
        ending.last_lines,
        [
            coloured.plain.as_str(),
            "caf\u{fffd} \u{fffd}\u{fffd} and on",
            "after a title",
            "bold red\tand a tab saved",
            "a cut escape at the end",
        ]
    );
}

#[test]
fn a_line_of_ten_megabytes_is_cut_and_the_next_line_still_counts() {
    let (_folder, log) = log();
    let now = Instant::now();
    let mut watch = Watch::new(log.clone(), now);
    let mut huge = vec![b'x'; 10 << 20];
    huge.push(b'\n');
    append(&log, &huge);
    append(&log, being_made(9).raw);
    assert_eq!(
        watch.poll(now, Duration::ZERO).shaders,
        Some(Shaders { left: 9, all: None })
    );
    let ending = watch.end(BY_ITSELF);
    // A line is kept up to 8 KiB.
    assert_eq!(ending.last_lines[0], "x".repeat(8192) + "...");
    assert_eq!(ending.last_lines.len(), 2);
}
