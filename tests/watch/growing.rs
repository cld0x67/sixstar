//! What the caller learns from a log while the game runs.

use std::path::Path;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use sixstar::engine::watch::{
    Ended, INTERVAL, SILENT_AFTER, Shaders, Silence, Status, Verdict, Watch,
};

use crate::larp::{all_made, being_made, exited, presenting, queued};
use crate::{append, log};

/// Another thread appends `text` while the caller asks every [`INTERVAL`]; returns how long after
/// the write the caller saw `wanted`.
fn learn(watch: &mut Watch, log: &Path, text: String, wanted: &Status) -> Duration {
    let (sent, written) = mpsc::channel();
    let log = log.to_owned();
    let writer = thread::spawn(move || {
        // Between two asks, so that the caller's own rhythm is part of the wait.
        thread::sleep(INTERVAL / 2 + Duration::from_millis(30));
        append(&log, text);
        sent.send(Instant::now()).unwrap();
    });
    let start = Instant::now();
    let mut status;
    loop {
        status = watch.poll(Instant::now(), Duration::ZERO);
        if status == *wanted || start.elapsed() > Duration::from_secs(5) {
            break;
        }
        thread::sleep(INTERVAL);
    }
    let seen = Instant::now();
    writer.join().unwrap();
    assert_eq!(status, *wanted);
    seen.duration_since(written.recv().unwrap())
}

#[test]
fn the_caller_learns_within_a_second_what_the_growing_log_says() {
    let (_folder, log) = log();
    let mut watch = Watch::new(log.clone(), Instant::now());
    let preparing = |left, all| Status {
        shaders: Some(Shaders { left, all }),
        ..Status::default()
    };
    let stages = [
        (queued(93_535, 93_535).raw, preparing(93_535, Some(93_535))),
        (
            presenting().raw,
            Status {
                pictures: true,
                ..preparing(93_535, Some(93_535))
            },
        ),
        (
            being_made(61_234).raw,
            Status {
                pictures: true,
                ..preparing(61_234, Some(93_535))
            },
        ),
        (
            all_made(93_899).raw,
            Status {
                pictures: true,
                ..Status::default()
            },
        ),
    ];
    for (text, wanted) in stages {
        let took = learn(&mut watch, &log, text, &wanted);
        assert!(took < Duration::from_secs(1), "{took:?} for {wanted:?}");
    }
}

#[test]
fn a_first_start_counts_down_without_a_total_and_a_batch_ends_at_zero() {
    let (_folder, log) = log();
    let now = Instant::now();
    let mut watch = Watch::new(log.clone(), now);
    let mut after = |line: crate::larp::Line| {
        append(&log, line.raw);
        watch.poll(now, Duration::ZERO).shaders
    };
    // Nothing listed by an earlier run: larp has nothing to prepare yet.
    assert_eq!(after(queued(0, 0)), None);
    assert_eq!(
        after(being_made(58_003)),
        Some(Shaders {
            left: 58_003,
            all: None
        })
    );
    assert_eq!(after(being_made(1)), Some(Shaders { left: 1, all: None }));
    assert_eq!(after(being_made(0)), None);
    assert_eq!(
        after(queued(120, 100)),
        Some(Shaders {
            left: 100,
            all: Some(100)
        })
    );
    assert_eq!(after(being_made(0)), None);
    // The total belongs to the batch that ended.
    assert_eq!(
        after(being_made(40)),
        Some(Shaders {
            left: 40,
            all: None
        })
    );
}

#[test]
fn after_the_hold_only_a_batch_larp_shows_is_a_wait() {
    let (_folder, log) = log();
    let now = Instant::now();
    let mut watch = Watch::new(log.clone(), now);
    let mut after = |line: crate::larp::Line| {
        append(&log, line.raw);
        watch.poll(now, Duration::ZERO).shaders
    };
    assert_eq!(after(queued(0, 0)), None);
    // Held at its menu, larp shows every count.
    assert_eq!(after(being_made(3)), Some(Shaders { left: 3, all: None }));
    assert_eq!(after(all_made(3)), None);
    // In play, larp shows no bar for a handful made beside the pictures.
    assert_eq!(after(being_made(3)), None);
    assert_eq!(after(being_made(9)), None);
    // A batch of ten or more it shows, down to its last one.
    assert_eq!(
        after(being_made(10)),
        Some(Shaders {
            left: 10,
            all: None
        })
    );
    assert_eq!(after(being_made(4)), Some(Shaders { left: 4, all: None }));
    assert_eq!(after(being_made(0)), None);
    assert_eq!(after(being_made(4)), None);
}

#[test]
fn silence_is_said_from_a_minute_on_with_the_processor_time() {
    let (_folder, log) = log();
    let start = Instant::now();
    let at = |seconds: f64| start + Duration::from_secs_f64(seconds);
    let busy = Duration::from_secs;
    let mut watch = Watch::new(log.clone(), start);
    // A log that never comes is silent from the start of the watch.
    assert_eq!(
        watch.poll(at(60.0), busy(4)).silence,
        Some(Silence {
            quiet_for: SILENT_AFTER,
            processor_time: busy(4),
            busy_meanwhile: busy(4),
        })
    );
    append(&log, presenting().raw);
    assert_eq!(watch.poll(at(61.0), busy(5)).silence, None);
    assert_eq!(watch.poll(at(120.999), busy(40)).silence, None);
    assert_eq!(
        watch.poll(at(121.0), busy(50)).silence,
        Some(Silence {
            quiet_for: SILENT_AFTER,
            processor_time: busy(50),
            busy_meanwhile: busy(45),
        })
    );
    append(&log, being_made(5).raw);
    assert_eq!(watch.poll(at(122.0), busy(51)).silence, None);
}

#[test]
fn a_silent_busy_first_start_of_half_an_hour_stays_a_running_game() {
    let (_folder, log) = log();
    let start = Instant::now();
    let mut watch = Watch::new(log.clone(), start);
    append(&log, queued(93_535, 93_535).raw);
    let preparing = Some(Shaders {
        left: 93_535,
        all: Some(93_535),
    });
    assert_eq!(
        watch.poll(start, Duration::ZERO),
        Status {
            shaders: preparing,
            ..Status::default()
        }
    );
    // Sixteen threads compile while larp writes nothing.
    for seconds in (10..=30 * 60).step_by(10) {
        let processor_time = Duration::from_secs(16 * seconds);
        let quiet_for = Duration::from_secs(seconds);
        assert_eq!(
            watch.poll(start + quiet_for, processor_time),
            Status {
                shaders: preparing,
                silence: (quiet_for >= SILENT_AFTER).then_some(Silence {
                    quiet_for,
                    processor_time,
                    busy_meanwhile: processor_time,
                }),
                ..Status::default()
            }
        );
    }
    append(&log, all_made(93_899).raw + &exited(0).raw);
    assert_eq!(
        watch.end(Ended::ByItself { code: Some(0) }).verdict,
        Verdict::Ended
    );
}
