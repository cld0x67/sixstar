//! What the caller learns from a log while the game runs.

use std::time::{Duration, Instant};

use sixstar::engine::watch::{
    Crash, Ended, INTERVAL, SILENT_AFTER, Shaders, Silence, Status, Verdict, Watch,
};

use crate::larp::{
    all_made, being_made, error, exited, input_during_warmup, let_go, let_go_v141, maker_progress,
    presenting, queued, render_phases_built, render_phases_built_for_queued_pipelines, warmup_done,
};
use crate::{append, log};

#[test]
fn the_caller_learns_within_a_second_what_the_growing_log_says() {
    let (_folder, log) = log();
    let now = Instant::now();
    let mut watch = Watch::new(log.clone(), now);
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
    // The caller asks every `INTERVAL`, and the code's part of the promise is what the next ask
    // after a write knows. How long the runner takes to schedule that ask is not measured.
    assert!(
        INTERVAL < Duration::from_secs(1),
        "the caller's own wait between asks is {INTERVAL:?}"
    );
    for (text, wanted) in stages {
        assert_ne!(
            watch.poll(now, Duration::ZERO),
            wanted,
            "known before it was written"
        );
        append(&log, text);
        assert_eq!(
            watch.poll(now, Duration::ZERO),
            wanted,
            "the next ask after the write"
        );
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

/// The counts of `sixstar-run-000008.log` around Vodka Continued's rises: 48,538, then 55,615
/// at the first rise when the title queued its batch, 55,423, 54,383, 54,222 and 54,664 at a
/// small batch, 77,034 and 76,997 at its next, then 22,561, 478 and 0. With no total named,
/// the first rise names one, the new count; each later rise adds itself to it, so the count
/// made stays.
#[test]
fn a_rising_count_with_no_total_names_a_total_and_the_count_made_stays() {
    const LOG: [&str; 11] = [
        "2026-12-26T10:00:35.003339Z  INFO larp_gpu::host: 52.6 fps, 19.0 ms/frame (1.7 ms \
         preparing: copies 0.0 ms 0.0 MB; 0.0 ms on the GPU; 0.0 ms copying back 0.0 MB), 3 \
         draws/frame; dropped per frame: 0 without a host pipeline (48538 being made), 0 indirect \
         executions; card_copies=0.0/frame card_barriers=0.0/frame",
        "2026-12-26T10:00:40.338185Z  INFO larp_gpu::host: 5.8 fps, 173.1 ms/frame (0.2 ms \
         preparing: copies 0.0 ms 0.0 MB; 0.0 ms on the GPU; 0.0 ms copying back 0.0 MB), 3 \
         draws/frame; dropped per frame: 0 without a host pipeline (55615 being made), 0 indirect \
         executions; card_copies=0.0/frame card_barriers=0.0/frame",
        "2026-12-26T10:00:45.356190Z  INFO larp_gpu::host: 62.0 fps, 16.1 ms/frame (0.1 ms \
         preparing: copies 0.0 ms 0.0 MB; 0.0 ms on the GPU; 0.0 ms copying back 0.0 MB), 13 \
         draws/frame; dropped per frame: 0 without a host pipeline (55423 being made), 0 indirect \
         executions; card_copies=0.0/frame card_barriers=0.0/frame",
        "2026-12-26T10:02:46.115847Z  INFO larp_gpu::host: 60.9 fps, 16.4 ms/frame (0.1 ms \
         preparing: copies 0.0 ms 0.0 MB; 0.0 ms on the GPU; 0.0 ms copying back 0.0 MB), 13 \
         draws/frame; dropped per frame: 0 without a host pipeline (54383 being made), 0 indirect \
         executions; card_copies=0.0/frame card_barriers=0.0/frame",
        "2026-12-26T10:03:06.199394Z  INFO larp_gpu::host: 63.9 fps, 15.6 ms/frame (0.1 ms \
         preparing: copies 0.0 ms 0.0 MB; 0.0 ms on the GPU; 0.0 ms copying back 0.0 MB), 6 \
         draws/frame; dropped per frame: 0 without a host pipeline (54222 being made), 0 indirect \
         executions; card_copies=0.0/frame card_barriers=0.0/frame",
        "2026-12-26T10:03:11.220005Z  INFO larp_gpu::host: 57.7 fps, 17.3 ms/frame (2.8 ms \
         preparing: copies 0.0 ms 0.0 MB; 0.0 ms on the GPU; 0.0 ms copying back 0.0 MB), 12 \
         draws/frame; dropped per frame: 0 without a host pipeline (54664 being made), 0 indirect \
         executions; card_copies=0.0/frame card_barriers=0.0/frame",
        "2026-12-26T10:03:16.234591Z  INFO larp_gpu::host: 60.5 fps, 16.5 ms/frame (0.2 ms \
         preparing: copies 0.0 ms 0.0 MB; 0.0 ms on the GPU; 0.0 ms copying back 0.0 MB), 12 \
         draws/frame; dropped per frame: 0 without a host pipeline (77034 being made), 0 indirect \
         executions; card_copies=0.0/frame card_barriers=0.0/frame",
        "2026-12-26T10:03:26.293567Z  INFO larp_gpu::host: 59.7 fps, 16.7 ms/frame (0.3 ms \
         preparing: copies 0.0 ms 0.0 MB; 0.0 ms on the GPU; 0.0 ms copying back 0.0 MB), 12 \
         draws/frame; dropped per frame: 0 without a host pipeline (76997 being made), 0 indirect \
         executions; card_copies=0.0/frame card_barriers=0.0/frame",
        "2026-12-26T10:04:21.669572Z  INFO larp_gpu::host: 60.0 fps, 16.7 ms/frame (0.1 ms \
         preparing: copies 0.0 ms 0.0 MB; 0.0 ms on the GPU; 0.0 ms copying back 0.0 MB), 12 \
         draws/frame; dropped per frame: 0 without a host pipeline (22561 being made), 0 indirect \
         executions; card_copies=0.0/frame card_barriers=0.0/frame",
        "2026-12-26T10:07:27.739228Z  INFO larp_gpu::host: 60.0 fps, 16.7 ms/frame (0.1 ms \
         preparing: copies 0.0 ms 0.0 MB; 0.0 ms on the GPU; 0.0 ms copying back 0.0 MB), 11 \
         draws/frame; dropped per frame: 0 without a host pipeline (478 being made), 0 indirect \
         executions; card_copies=0.0/frame card_barriers=0.0/frame",
        "2026-12-26T10:07:32.773793Z  INFO larp_gpu::host: 60.0 fps, 16.7 ms/frame (0.1 ms \
         preparing: copies 0.0 ms 0.0 MB; 0.0 ms on the GPU; 0.0 ms copying back 0.0 MB), 11 \
         draws/frame; dropped per frame: 0 without a host pipeline (0 being made), 0 indirect \
         executions; card_copies=0.0/frame card_barriers=0.0/frame",
    ];
    let (_folder, log) = log();
    let now = Instant::now();
    let mut watch = Watch::new(log.clone(), now);
    let mut lines: Vec<String> = LOG.iter().map(|line| format!("{line}\n")).collect();
    // After zero the wait ends: the next batch starts at its own count, with no total.
    lines.push(being_made(15).raw);
    let wanted = [
        Some(Shaders {
            left: 48_538,
            all: None,
        }),
        Some(Shaders {
            left: 55_615,
            all: Some(55_615),
        }),
        Some(Shaders {
            left: 55_423,
            all: Some(55_615),
        }),
        Some(Shaders {
            left: 54_383,
            all: Some(55_615),
        }),
        Some(Shaders {
            left: 54_222,
            all: Some(55_615),
        }),
        Some(Shaders {
            left: 54_664,
            all: Some(56_057),
        }),
        Some(Shaders {
            left: 77_034,
            all: Some(78_427),
        }),
        Some(Shaders {
            left: 76_997,
            all: Some(78_427),
        }),
        Some(Shaders {
            left: 22_561,
            all: Some(78_427),
        }),
        Some(Shaders {
            left: 478,
            all: Some(78_427),
        }),
        None,
        Some(Shaders {
            left: 15,
            all: None,
        }),
    ];
    let mut made: Option<u64> = None;
    for (line, wanted) in lines.iter().zip(wanted) {
        append(&log, line);
        let shaders = watch.poll(now, Duration::ZERO).shaders;
        assert_eq!(shaders, wanted, "{line}");
        let done = match shaders {
            Some(Shaders {
                left,
                all: Some(all),
            }) => Some(all - left),
            _ => None,
        };
        if let (Some(before), Some(done)) = (made, done) {
            assert!(done >= before, "{before} made became {done}: {line}");
        }
        made = done;
    }
}

/// The queued count and the first counts of `sixstar-run-000009.log`: 83,543 listed, then 88,460
/// being made when the title queued its batch, and 19,052 and 18,364 after. A named total grows
/// with the batch the title queues, so the count made never falls.
#[test]
fn a_named_total_grows_with_the_batch_the_title_queues() {
    const LOG: [&str; 4] = [
        "2026-12-26T10:16:53.600199Z  INFO larp_gpu::pipeline::make: pipelines: those of the \
         title's creations in earlier runs are queued listed=83543 drawn_only=false \
         related_preloads=0 selected=83543 stored_shaders=19056 queued=83543 quad_mask_variants=7052 \
         drawn_preloads=2101 their_target_sets=3 without_a_stored_shader=0 ms=1567",
        "2026-12-26T10:16:58.501697Z  INFO larp_gpu::host: 48.6 fps, 20.6 ms/frame (0.2 ms \
         preparing: copies 0.0 ms 0.0 MB; 0.0 ms on the GPU; 0.0 ms copying back 0.0 MB), 3 \
         draws/frame; dropped per frame: 0 without a host pipeline (88460 being made), 0 indirect \
         executions; card_copies=0.0/frame card_barriers=0.0/frame",
        "2026-12-26T10:17:07.478829Z  INFO larp_gpu::host: 8.3 fps, 120.6 ms/frame (0.1 ms \
         preparing: copies 0.0 ms 0.0 MB; 0.0 ms on the GPU; 0.0 ms copying back 0.0 MB), 3 \
         draws/frame; dropped per frame: 0 without a host pipeline (19052 being made), 0 indirect \
         executions; card_copies=0.0/frame card_barriers=0.0/frame",
        "2026-12-26T10:17:12.493782Z  INFO larp_gpu::host: 61.0 fps, 16.4 ms/frame (0.1 ms \
         preparing: copies 0.0 ms 0.0 MB; 0.0 ms on the GPU; 0.0 ms copying back 0.0 MB), 13 \
         draws/frame; dropped per frame: 0 without a host pipeline (18364 being made), 0 indirect \
         executions; card_copies=0.0/frame card_barriers=0.0/frame",
    ];
    let (_folder, log) = log();
    let now = Instant::now();
    let mut watch = Watch::new(log.clone(), now);
    let mut lines: Vec<String> = LOG.iter().map(|line| format!("{line}\n")).collect();
    // A batch queued after some are made grows the total by what it adds: 16,364 made stays.
    lines.push(being_made(20_000).raw);
    lines.push(being_made(19_000).raw);
    let wanted = [
        Shaders {
            left: 83_543,
            all: Some(83_543),
        },
        Shaders {
            left: 88_460,
            all: Some(88_460),
        },
        Shaders {
            left: 19_052,
            all: Some(88_460),
        },
        Shaders {
            left: 18_364,
            all: Some(88_460),
        },
        Shaders {
            left: 20_000,
            all: Some(90_096),
        },
        Shaders {
            left: 19_000,
            all: Some(90_096),
        },
    ];
    let mut made: Option<u64> = None;
    for (line, wanted) in lines.iter().zip(wanted) {
        append(&log, line);
        let shaders = watch.poll(now, Duration::ZERO).shaders.expect("a wait");
        assert_eq!(shaders, wanted, "{line}");
        let done = shaders.all.expect("a total").saturating_sub(shaders.left);
        if let Some(before) = made {
            assert!(done >= before, "{line}: {before} made became {done}");
        }
        made = Some(done);
    }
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

/// larp v1.4.0 ends the wait with either made line; its `the title gets its input during warmup`
/// line alone says nothing is done.
#[test]
fn a_warmup_line_alone_keeps_the_shader_wait_and_either_made_line_ends_it() {
    let (_folder, first_log) = log();
    let now = Instant::now();
    let mut watch = Watch::new(first_log.clone(), now);
    append(&first_log, being_made(5).raw);
    append(&first_log, input_during_warmup(5).raw);
    assert_eq!(
        watch.poll(now, Duration::ZERO),
        Status {
            shaders: Some(Shaders { left: 5, all: None }),
            ..Status::default()
        }
    );
    append(&first_log, being_made(4).raw);
    assert_eq!(
        watch.poll(now, Duration::ZERO).shaders,
        Some(Shaders { left: 4, all: None })
    );
    for made in [all_made as fn(u64) -> crate::larp::Line, warmup_done] {
        let (_folder, log) = log();
        let now = Instant::now();
        let mut watch = Watch::new(log.clone(), now);
        append(&log, being_made(4).raw);
        assert_eq!(
            watch.poll(now, Duration::ZERO).shaders,
            Some(Shaders { left: 4, all: None })
        );
        append(&log, made(4).raw);
        assert_eq!(watch.poll(now, Duration::ZERO).shaders, None);
    }
}

/// Another maker's build reports its pipeline work every 10 s, in two holds before the title
/// gets its input. A batch's zero does not mean the input came: the next batch counts again.
/// After the render phases are built the title has its input, and no progress line says
/// preparing during play.
#[test]
fn a_makers_pipeline_progress_counts_down_until_the_title_gets_its_input() {
    let (_folder, log) = log();
    let now = Instant::now();
    let mut watch = Watch::new(log.clone(), now);
    let mut after = |line: crate::larp::Line| {
        append(&log, line.raw);
        watch.poll(now, Duration::ZERO).shaders
    };
    assert_eq!(
        after(maker_progress(1_200, 3_400)),
        Some(Shaders {
            left: 3_400,
            all: Some(4_600)
        })
    );
    assert_eq!(after(maker_progress(4_600, 0)), None);
    assert_eq!(
        after(maker_progress(500, 2_100)),
        Some(Shaders {
            left: 2_100,
            all: Some(2_600)
        })
    );
    assert_eq!(after(render_phases_built()), None);
    // The title plays now: a later progress line never shows preparing again.
    assert_eq!(after(maker_progress(0, 900)), None);
}

/// larp v1.4.0 writes the first render-phases line and v1.4.1 and later the second: the wait for
/// shaders is over after either.
#[test]
fn the_render_phases_line_ends_the_wait_in_either_wording() {
    for line in [
        render_phases_built(),
        render_phases_built_for_queued_pipelines(),
    ] {
        let (_folder, log) = log();
        let now = Instant::now();
        let mut watch = Watch::new(log.clone(), now);
        append(&log, being_made(5).raw);
        append(&log, line.raw);
        assert_eq!(watch.poll(now, Duration::ZERO).shaders, None);
    }
}

/// larp v1.4.1 and v1.4.2 let the title start while pipelines stay queued: the window shows a
/// playing game from that line on, and no count of the same run brings the shader wait back.
#[test]
fn after_the_let_go_line_the_game_plays_and_no_count_brings_the_wait_back() {
    for let_go_line in [let_go(1_800, 50_000), let_go_v141(1_800, 50_000)] {
        let (_folder, log) = log();
        let now = Instant::now();
        let mut watch = Watch::new(log.clone(), now);
        append(&log, queued(93_535, 93_535).raw);
        append(&log, presenting().raw);
        append(&log, being_made(50_000).raw);
        assert_eq!(
            watch.poll(now, Duration::ZERO),
            Status {
                pictures: true,
                shaders: Some(Shaders {
                    left: 50_000,
                    all: Some(93_535)
                }),
                ..Status::default()
            }
        );
        append(&log, let_go_line.raw);
        assert_eq!(
            watch.poll(now, Duration::ZERO),
            Status {
                pictures: true,
                ..Status::default()
            }
        );
        for line in [
            queued(40_000, 40_000).raw,
            being_made(40_000).raw,
            all_made(50_000).raw,
            being_made(20_000).raw,
        ] {
            append(&log, line);
            assert_eq!(
                watch.poll(now, Duration::ZERO),
                Status {
                    pictures: true,
                    ..Status::default()
                }
            );
        }
    }
}

/// A progress or render-phases line is the game's own output: it changes only the shader wait,
/// never the pictures, the silence or how the run ends.
#[test]
fn forged_maker_progress_lines_change_only_the_shader_wait() {
    let (_folder, log) = log();
    let now = Instant::now();
    let mut watch = Watch::new(log.clone(), now);
    append(&log, maker_progress(1_200, 3_400).raw);
    assert_eq!(
        watch.poll(now, Duration::ZERO),
        Status {
            shaders: Some(Shaders {
                left: 3_400,
                all: Some(4_600)
            }),
            ..Status::default()
        }
    );
    append(&log, render_phases_built().raw);
    assert_eq!(watch.poll(now, Duration::ZERO), Status::default());
    append(&log, maker_progress(0, 900).raw);
    assert_eq!(watch.poll(now, Duration::ZERO), Status::default());
    // A forged line carrying both a progress phrase and a failure larp documents still ends the
    // run with that line named: the phrase changes only the wait, never hides the failure.
    append(
        &log,
        error(
            "larp_gpu::pipeline::make::banner",
            "pipeline progress: queue and pipeline cache activity made=1 waiting=2; larp: \
             unhandled exception 0x80000003",
        )
        .raw,
    );
    append(&log, exited(3).raw);
    let ending = watch.end(Ended::ByItself { code: Some(3) });
    assert!(
        matches!(
            ending.verdict,
            Verdict::Crashed(Crash {
                code: Some(3),
                line: Some(_),
                ..
            })
        ),
        "{:?}",
        ending.verdict
    );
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
