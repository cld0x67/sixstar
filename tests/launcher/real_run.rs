//! The first run on Play as the launcher's own state shows it: the share carried over a second
//! Play, the shader percentage that holds, the time left for downloads, and what is left to
//! download before the first Play.

#![cfg(target_os = "linux")]

use std::fs;
use std::thread;
use std::time::Duration;

use sixstar::engine::fetch::{Cancel, Progress as Fetched, Step as FetchStep};
use sixstar::engine::setup::{Event as SetupEvent, Files, Host, Part, Planned, Ready, SetupError};
use sixstar::engine::state::DataFolder;
use sixstar::ui::{Event, Phase, Progress, Stage};

use crate::play::{keep, parts, picked, ready, running, say};
use crate::{FakeCheck, Home, Run, Setup as Parts};

const SHADERS_TIME: &str = "10 to 30 min for shaders.";
const G7: &str = "Stopped. Press Play to resume.";
const QUEUED: &str = "2026-12-13T09:00:00.000000Z  INFO larp_gpu::pipeline::make: pipelines: \
                      those of the title's creations in earlier runs are queued listed=";
const ALL_MADE: &str = "2026-12-13T09:00:00.000000Z  INFO larp_gpu::pipeline::make: pipelines: \
                        every queued one is made, the title gets its input made=60619";
const PROGRESS: &str = "2026-12-13T09:00:00.000000Z  INFO larp_gpu::pipeline::make: pipeline \
                        progress: queue and pipeline cache activity";

fn plan(download_larp: u64, download_proton: u64) -> SetupEvent {
    SetupEvent::Plan(vec![
        Planned {
            part: Part::Larp,
            version: "v1.3.1".to_owned(),
            download: download_larp,
            size: 2_000_000,
        },
        Planned {
            part: Part::Proton,
            version: "GE-Proton11-17".to_owned(),
            download: download_proton,
            size: 1_000_000,
        },
        Planned {
            part: Part::WindowsFolder,
            version: String::new(),
            download: 0,
            size: 0,
        },
    ])
}

fn fetching(part: Part, step: FetchStep, done: u64, total: u64) -> SetupEvent {
    SetupEvent::Fetching {
        part,
        progress: Fetched { step, done, total },
    }
}

/// First Play: larp is in, Proton half downloaded, and the person cancels. Second Play: the same
/// plan with larp already here; the bar starts where it stood and never goes back.
fn resumed_after_cancel(
    _data: &DataFolder,
    _files: &Files,
    host: &Host,
    cancel: &Cancel,
    report: &mut dyn FnMut(SetupEvent),
) -> Result<Ready, SetupError> {
    let root = host.person_home.clone();
    if !root.join("first-done").exists() {
        fs::write(root.join("first-done"), b"").expect("mark the first Play");
        report(plan(2_000_000, 1_000_000));
        report(fetching(
            Part::Larp,
            FetchStep::Downloading,
            2_000_000,
            2_000_000,
        ));
        report(SetupEvent::Done { part: Part::Larp });
        report(fetching(
            Part::Proton,
            FetchStep::Downloading,
            500_000,
            1_000_000,
        ));
        while !cancel.is_cancelled() {
            thread::sleep(Duration::from_millis(10));
        }
        return Err(SetupError::Cancelled);
    }
    report(plan(0, 1_000_000));
    fs::write(root.join("planned"), b"").expect("mark the plan");
    while !root.join("go").exists() {
        thread::sleep(Duration::from_millis(10));
    }
    report(fetching(
        Part::Proton,
        FetchStep::Downloading,
        500_000,
        1_000_000,
    ));
    while !cancel.is_cancelled() {
        thread::sleep(Duration::from_millis(10));
    }
    Err(SetupError::Cancelled)
}

/// A second Play after Cancel starts at the share the first stood at or higher, counting the part
/// that was already brought; what is still to download before the first Play shrinks with it.
#[test]
fn a_second_play_starts_at_the_share_the_first_stood_at() {
    let home = Home::new("real-run-resume");
    keep(&home, &picked(&home));
    let setup = Parts {
        prepare: resumed_after_cancel,
        ..parts()
    };
    let mut run = Run::start_with(&home, &FakeCheck::default(), setup);
    let before = ready(&mut run);
    assert_eq!(before.play_time, None, "no game has started yet");
    assert!(
        before.ready.total > 0,
        "the signed list names the downloads"
    );
    assert_eq!(before.ready.have, 0, "nothing is downloaded yet");

    run.handle(Event::Play);
    let first = run.until("Proton half downloaded", |screen| {
        matches!(
            &screen.stage,
            Stage::Getting(getting)
                if getting.steps.iter().any(|step| step.progress
                    == Progress::Active {
                        done: 500_000,
                        total: 1_000_000,
                    })
        )
    });
    let Stage::Getting(getting) = &first.stage else {
        unreachable!("waited for it")
    };
    let stood = getting.share;
    assert!(stood > 700, "{stood}");
    run.handle(Event::CancelGetting);
    let cancelled = run.until("stopped", |screen| {
        screen.stage == Stage::Failed(G7.to_owned())
    });
    assert!(
        cancelled.ready.have > 0,
        "the parts brought count as downloaded"
    );
    let after_cancel = cancelled.ready;

    run.handle(Event::Play);
    let planned = run.until("the plan of the second Play", |screen| {
        matches!(
            &screen.stage,
            Stage::Getting(getting)
                if getting.steps.get(1).is_some_and(|step| step.progress == Progress::Waiting)
        )
    });
    let Stage::Getting(getting) = &planned.stage else {
        unreachable!("waited for it")
    };
    assert!(
        getting.share >= stood,
        "the bar went back from {stood} to {}",
        getting.share
    );
    assert!(
        planned.ready.have >= after_cancel.have,
        "what was downloaded stays counted"
    );
    assert!(
        planned.ready.total - planned.ready.have <= after_cancel.total - after_cancel.have,
        "what is left to download never grows"
    );

    fs::write(home.root.join("go"), b"").expect("let Proton go on");
    let resumed = run.until("Proton resumes at half", |screen| {
        matches!(
            &screen.stage,
            Stage::Getting(getting)
                if getting.steps.iter().any(|step| step.progress
                    == Progress::Active {
                        done: 500_000,
                        total: 1_000_000,
                    })
        )
    });
    let Stage::Getting(getting) = &resumed.stage else {
        unreachable!("waited for it")
    };
    assert!(getting.share >= stood, "{stood} -> {}", getting.share);
    run.handle(Event::CancelGetting);
    run.until("stopped again", |screen| {
        screen.stage == Stage::Failed(G7.to_owned())
    });
}

/// The time left for downloads stands only while something is still to download; once every byte
/// is in, only the shaders' time stands.
fn downloads_then_unpacks(
    _data: &DataFolder,
    _files: &Files,
    host: &Host,
    cancel: &Cancel,
    report: &mut dyn FnMut(SetupEvent),
) -> Result<Ready, SetupError> {
    let root = host.person_home.clone();
    report(SetupEvent::Plan(vec![
        Planned {
            part: Part::Larp,
            version: "v1.3.1".to_owned(),
            download: 2_000_000,
            size: 2_000_000,
        },
        Planned {
            part: Part::WindowsFolder,
            version: String::new(),
            download: 0,
            size: 0,
        },
    ]));
    report(fetching(
        Part::Larp,
        FetchStep::Downloading,
        820_000,
        2_000_000,
    ));
    // The download's rate is trusted only after 2 s, so the test must wait that long.
    thread::sleep(Duration::from_millis(2_200));
    report(fetching(
        Part::Larp,
        FetchStep::Downloading,
        1_500_000,
        2_000_000,
    ));
    while !root.join("checking").exists() {
        thread::sleep(Duration::from_millis(10));
    }
    report(fetching(
        Part::Larp,
        FetchStep::Checking,
        2_000_000,
        2_000_000,
    ));
    while !root.join("unpacking").exists() {
        thread::sleep(Duration::from_millis(10));
    }
    report(fetching(
        Part::Larp,
        FetchStep::Unpacking,
        3_000_000,
        3_000_000,
    ));
    report(SetupEvent::Fetched { part: Part::Larp });
    report(SetupEvent::Preparing {
        part: Part::WindowsFolder,
    });
    while !cancel.is_cancelled() {
        thread::sleep(Duration::from_millis(10));
    }
    Err(SetupError::Cancelled)
}

#[test]
fn the_download_time_stands_only_while_a_download_is_left() {
    let home = Home::new("real-run-download-time");
    keep(&home, &picked(&home));
    let setup = Parts {
        prepare: downloads_then_unpacks,
        ..parts()
    };
    let mut run = Run::start_with(&home, &FakeCheck::default(), setup);
    ready(&mut run);
    run.handle(Event::Play);
    let downloading = run.until("the rate is known", |screen| {
        matches!(
            &screen.stage,
            Stage::Getting(getting)
                if getting.steps.iter().any(|step| step.progress
                    == Progress::Active {
                        done: 1_500_000,
                        total: 2_000_000,
                    })
        )
    });
    let Stage::Getting(getting) = &downloading.stage else {
        unreachable!("waited for it")
    };
    let left = getting.left.clone().expect("a time while downloading");
    assert!(left.contains("to download"), "{left}");

    fs::write(home.root.join("checking"), b"").expect("let the download finish");
    let checking = run.until("checking the bytes", |screen| {
        matches!(
            &screen.stage,
            Stage::Getting(getting)
                if getting.steps.iter().any(|step| step.progress == Progress::Checking)
        )
    });
    let Stage::Getting(getting) = &checking.stage else {
        unreachable!("waited for it")
    };
    assert_eq!(getting.left.as_deref(), Some(SHADERS_TIME));
    assert!(
        !getting
            .left
            .as_deref()
            .unwrap_or("")
            .contains("to download")
    );

    fs::write(home.root.join("unpacking"), b"").expect("let the unpacking begin");
    let preparing = run.until("the Windows folder", |screen| {
        matches!(
            &screen.stage,
            Stage::Getting(getting)
                if getting.steps.iter().any(|step| step.progress == Progress::Preparing)
        )
    });
    let Stage::Getting(getting) = &preparing.stage else {
        unreachable!("waited for it")
    };
    assert_eq!(getting.left.as_deref(), Some(SHADERS_TIME));
    run.handle(Event::CancelGetting);
    run.until("stopped", |screen| {
        screen.stage == Stage::Failed(G7.to_owned())
    });
}

/// What the game's stand-in writes: a batch whose total grows while the percentage is shown,
/// then the batch ends and a new one starts.
fn growing_shaders(home: &Home) -> String {
    let step = |name: &str| home.root.join(name);
    format!(
        "cat <<'LINE'\n{PROGRESS} waiting=35836 made=17444\nLINE\nwhile [ ! -e '{}' ]; do \
         sleep 0.05; done\ncat <<'LINE'\n{PROGRESS} waiting=42667 made=17952\nLINE\nwhile [ ! \
         -e '{}' ]; do sleep 0.05; done\ncat <<'LINE'\n{PROGRESS} waiting=40000 made=20619\nLINE\n\
         while [ ! -e '{}' ]; do sleep 0.05; done\ncat <<'LINE'\n{ALL_MADE}\nLINE\nwhile [ ! -e \
         '{}' ]; do sleep 0.05; done\ncat <<'LINE'\n{QUEUED}500 queued=500\nLINE\nexec sleep 600",
        step("more").display(),
        step("pass").display(),
        step("done").display(),
        step("second").display()
    )
}

#[test]
fn the_shader_percentage_holds_until_the_real_share_passes_it() {
    let home = Home::new("real-run-shaders");
    keep(&home, &picked(&home));
    say(&home, "stand-in.sh", &growing_shaders(&home));
    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    ready(&mut run);
    run.launcher.shown_on(1000, 680);
    run.handle(Event::Play);
    let first = run.until("17,444 of 53,280 shaders", |screen| {
        matches!(
            &screen.stage,
            Stage::Running(running)
                if running.phase
                    == Phase::Shaders {
                        left: 53_280 - 17_444,
                        all: Some(53_280),
                    }
        )
    });
    assert_eq!(first.shaders_share, Some(327));

    fs::write(home.root.join("more"), b"").expect("let the total grow");
    let grown = run.until("17,952 of 60,619 shaders", |screen| {
        matches!(
            &screen.stage,
            Stage::Running(running)
                if running.phase
                    == Phase::Shaders {
                        left: 60_619 - 17_952,
                        all: Some(60_619),
                    }
        )
    });
    assert_eq!(
        grown.shaders_share,
        Some(327),
        "the percentage went back while the total grew"
    );

    fs::write(home.root.join("pass"), b"").expect("let the real share pass it");
    let passed = run.until("20,619 of 60,619 shaders", |screen| {
        matches!(
            &screen.stage,
            Stage::Running(running)
                if running.phase
                    == Phase::Shaders {
                        left: 60_619 - 20_619,
                        all: Some(60_619),
                    }
        )
    });
    assert_eq!(passed.shaders_share, Some(340));

    fs::write(home.root.join("done"), b"").expect("let the first batch end");
    run.until("the batch ended", |screen| {
        matches!(
            &screen.stage,
            Stage::Running(running) if running.phase == Phase::Starting
        )
    });
    fs::write(home.root.join("second"), b"").expect("let the second batch start");
    let second = run.until("a new batch starts anew", |screen| {
        matches!(
            &screen.stage,
            Stage::Running(running)
                if running.phase
                    == Phase::Shaders {
                        left: 500,
                        all: Some(500),
                    }
        )
    });
    assert_eq!(second.shaders_share, Some(0));
    run.handle(Event::Stop);
    running(&mut run, Phase::Stopping);
}
