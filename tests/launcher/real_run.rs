//! The first run on Play as the launcher's own state shows it: the share carried over a second
//! Play, the shader percentage that holds, the time left for downloads, and what is left to
//! download before the first Play.

#![cfg(target_os = "linux")]

use std::fs;
use std::path::Path;
use std::thread;
use std::time::Duration;

use sixstar::engine::fetch::{
    self, Cancel, Package, Progress as Fetched, Sha256, Step as FetchStep,
};
use sixstar::engine::setup::{
    Event as SetupEvent, Files, Host, Part, Planned, Ready, Reset as SetupReset, SetupError,
};
use sixstar::engine::state::DataFolder;
use sixstar::ui::{Event, Page, Phase, Progress, Readiness, Screen, Section, Stage, StorageClear};

use crate::harness::leave_download;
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

fn fetching(part: Part, step: FetchStep, done: u64, total: u64) -> SetupEvent {
    SetupEvent::Fetching {
        part,
        progress: Fetched { step, done, total },
    }
}

/// The stand-in's parts, and how much of the Proton download its disk keeps between jobs.
const LARP_SIZE: u64 = 2_000_000;
const PROTON_SIZE: u64 = 1_000_000;
const KEPT_SIZE: u64 = 500_000;
/// Marks larp's part brought, where the stand-in keeps it: in the data folder.
const LARP_DONE: &str = "larp-done";
/// The bytes of every part the built-in list names for a first Play, as `places` counts them.
const FIRST_PLAY: u64 = 919_963_378;
/// How much of `SDL3.dll`'s package the stand-in leaves on the disk.
const SDL3_KEPT: u64 = 600_000;

/// The package whose kept download the stand-in keeps on the disk, in Proton's place of the plan.
fn kept_package() -> Package {
    Package {
        name: "proton".to_owned(),
        version: "1.0".to_owned(),
        addresses: vec!["https://example.invalid/proton".to_owned()],
        size: PROTON_SIZE,
        sha256: Sha256::from([7; 32]),
        kind: fetch::Kind::Zip,
        unpacked_size: 0,
    }
}

/// The plan the real setup makes from what is on the disk: larp once it is there, and Proton from
/// the bytes its unfinished download holds.
fn plan_on_disk(data: &DataFolder, report: &mut dyn FnMut(SetupEvent)) {
    let kept = fetch::have(data.path(), &kept_package());
    let has_larp = data.path().join(LARP_DONE).exists();
    report(SetupEvent::Plan(vec![
        Planned {
            part: Part::Larp,
            version: "v1.3.1".to_owned(),
            is_here: has_larp,
            download: if has_larp { 0 } else { LARP_SIZE },
            size: LARP_SIZE,
        },
        Planned {
            part: Part::Proton,
            version: "1.0".to_owned(),
            is_here: fetch::is_complete(data.path(), &kept_package()),
            download: PROTON_SIZE - kept,
            size: PROTON_SIZE,
        },
        Planned {
            part: Part::WindowsFolder,
            version: String::new(),
            is_here: false,
            download: 0,
            size: 0,
        },
    ]));
}

/// A setup that plans from the disk: the first Play brings larp whole and keeps half of Proton's
/// download, and every later Play keeps it and goes on once `go` exists.
fn keeps_download(
    data: &DataFolder,
    files: &Files,
    host: &Host,
    cancel: &Cancel,
    report: &mut dyn FnMut(SetupEvent),
) -> Result<Ready, SetupError> {
    plan_on_disk(data, report);
    if !data.path().join(LARP_DONE).exists() {
        report(fetching(
            Part::Larp,
            FetchStep::Downloading,
            LARP_SIZE,
            LARP_SIZE,
        ));
        report(SetupEvent::Done { part: Part::Larp });
        fs::write(data.path().join(LARP_DONE), b"").expect("note larp is here");
        leave_download(data, &files.larp, LARP_SIZE);
        leave_download(data, &kept_package(), KEPT_SIZE);
        report(fetching(
            Part::Proton,
            FetchStep::Downloading,
            KEPT_SIZE,
            PROTON_SIZE,
        ));
    } else {
        while !host.person_home.join("go").exists() && !cancel.is_cancelled() {
            thread::sleep(Duration::from_millis(10));
        }
        if cancel.is_cancelled() {
            return Err(SetupError::Cancelled);
        }
        report(fetching(
            Part::Proton,
            FetchStep::Downloading,
            KEPT_SIZE,
            PROTON_SIZE,
        ));
    }
    while !cancel.is_cancelled() {
        thread::sleep(Duration::from_millis(10));
    }
    Err(SetupError::Cancelled)
}

/// The reset of the Windows folder as the real one begins: a plan from the disk, cancelled before
/// it brings the rest.
fn reset_planning_from_disk(
    data: &DataFolder,
    _files: &Files,
    _host: &Host,
    cancel: &Cancel,
    report: &mut dyn FnMut(SetupEvent),
) -> Result<SetupReset, SetupError> {
    plan_on_disk(data, report);
    while !cancel.is_cancelled() {
        thread::sleep(Duration::from_millis(10));
    }
    Err(SetupError::Cancelled)
}

/// Wine's settings window as the real one begins: a plan from the disk, cancelled before it opens.
fn winecfg_planning_from_disk(
    data: &DataFolder,
    _files: &Files,
    _host: &Host,
    _wayland: Option<&Path>,
    cancel: &Cancel,
    report: &mut dyn FnMut(SetupEvent),
) -> Result<(), SetupError> {
    plan_on_disk(data, report);
    while !cancel.is_cancelled() {
        thread::sleep(Duration::from_millis(10));
    }
    Err(SetupError::Cancelled)
}

/// A Play after a Cancel while Proton was unpacked: its whole archive lies on the disk, and nothing
/// of it is unpacked.
fn finds_a_whole_archive(
    data: &DataFolder,
    _files: &Files,
    _host: &Host,
    cancel: &Cancel,
    report: &mut dyn FnMut(SetupEvent),
) -> Result<Ready, SetupError> {
    leave_download(data, &kept_package(), PROTON_SIZE);
    plan_on_disk(data, report);
    while !cancel.is_cancelled() {
        thread::sleep(Duration::from_millis(10));
    }
    Err(SetupError::Cancelled)
}

/// Its bytes are here, and the work on it is not done.
#[test]
fn a_part_whose_archive_waits_to_be_unpacked_is_not_shown_as_done() {
    let home = Home::new("real-run-whole-archive");
    keep(&home, &picked(&home));
    let setup = Parts {
        prepare: finds_a_whole_archive,
        ..parts()
    };
    let mut run = Run::start_with(&home, &FakeCheck::default(), setup);
    ready(&mut run);
    run.handle(Event::Play);
    let planned = run.until(
        "the plan",
        |screen| matches!(&screen.stage, Stage::Getting(getting) if getting.steps.len() == 3),
    );
    let Stage::Getting(getting) = &planned.stage else {
        unreachable!("waited for it")
    };
    let proton = getting.steps[1].progress;
    cancel_and_stop(&mut run, "stopped");
    assert_eq!(proton, Progress::Waiting, "Proton is not unpacked");
}

/// Plays until Proton's download stands at half, and gives the share it stood at.
fn play_until_half(run: &mut Run) -> u16 {
    run.handle(Event::Play);
    let first = run.until("Proton half downloaded", |screen| {
        matches!(
            &screen.stage,
            Stage::Getting(getting)
                if getting.steps.iter().any(|step| step.progress
                    == Progress::Active {
                        done: KEPT_SIZE,
                        total: PROTON_SIZE,
                    })
        )
    });
    let Stage::Getting(getting) = &first.stage else {
        unreachable!("waited for it")
    };
    getting.share
}

/// Cancels the job under way and waits until its cancelled state shows.
fn cancel_and_stop(run: &mut Run, what: &str) -> Screen {
    run.handle(Event::CancelGetting);
    run.until(what, |screen| screen.stage == Stage::Failed(G7.to_owned()))
}

/// The share a Play starts from, once its plan is listed.
fn plan_share(run: &mut Run, what: &str) -> u16 {
    run.handle(Event::Play);
    let planned = run.until(what, |screen| {
        matches!(
            &screen.stage,
            Stage::Getting(getting)
                if getting.steps.get(1).is_some_and(|step| step.progress == Progress::Waiting)
        )
    });
    let Stage::Getting(getting) = &planned.stage else {
        unreachable!("waited for it")
    };
    getting.share
}

/// A second Play after Cancel starts at the share the first stood at or higher, counting the part
/// that was already brought; what is still to download before the first Play shrinks with it.
#[test]
fn a_second_play_starts_at_the_share_the_first_stood_at() {
    let home = Home::new("real-run-resume");
    keep(&home, &picked(&home));
    let setup = Parts {
        prepare: keeps_download,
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

/// A fresh launcher asks the disk for the kept download, not its memory: its Play starts at the
/// share the cancelled one stood at.
#[test]
fn a_second_play_after_a_restart_starts_at_the_share_the_first_stood_at() {
    let home = Home::new("real-run-restart");
    keep(&home, &picked(&home));
    let stood = {
        let mut run = Run::start_with(
            &home,
            &FakeCheck::default(),
            Parts {
                prepare: keeps_download,
                ..parts()
            },
        );
        ready(&mut run);
        let stood = play_until_half(&mut run);
        assert!(stood > 700, "{stood}");
        cancel_and_stop(&mut run, "stopped");
        stood
    };

    let mut run = Run::start_with(
        &home,
        &FakeCheck::default(),
        Parts {
            prepare: keeps_download,
            ..parts()
        },
    );
    ready(&mut run);
    let planned = plan_share(&mut run, "the plan of the second Play");
    assert!(
        planned >= stood,
        "the bar went back from {stood} to {planned} after a restart"
    );
    cancel_and_stop(&mut run, "stopped again");
}

/// A reset of the Windows folder or winecfg between Cancel and the next Play plans from the same
/// kept download: the bar still starts at the share the first Play stood at.
#[test]
fn a_reset_or_winecfg_between_cancel_and_the_second_play_keeps_the_share() {
    for tool in ["reset", "winecfg"] {
        let home = Home::new(&format!("real-run-between-{tool}"));
        keep(&home, &picked(&home));
        let setup = Parts {
            prepare: keeps_download,
            reset: reset_planning_from_disk,
            winecfg: winecfg_planning_from_disk,
            ..parts()
        };
        let mut run = Run::start_with(&home, &FakeCheck::default(), setup);
        ready(&mut run);
        let stood = play_until_half(&mut run);
        assert!(stood > 700, "{tool}: {stood}");
        cancel_and_stop(&mut run, "stopped");

        // The reset or winecfg plans from the disk and is cancelled before it finishes.
        run.handle(if tool == "reset" {
            Event::ResetWindowsFolder
        } else {
            Event::OpenWinecfg
        });
        run.until(
            "the tool gets ready",
            |screen| matches!(&screen.stage, Stage::Getting(getting) if getting.steps.len() == 3),
        );
        cancel_and_stop(&mut run, "the tool stopped");

        let planned = plan_share(&mut run, "the plan of the second Play");
        assert!(
            planned >= stood,
            "{tool}: the bar went back from {stood} to {planned}"
        );
        cancel_and_stop(&mut run, "stopped again");
    }
}

/// Clearing the downloads in Storage deletes the kept bytes from the disk: the next Play starts
/// lower than the first one stood.
#[test]
fn the_share_is_lower_once_the_kept_download_is_gone() {
    let home = Home::new("real-run-kept-gone");
    keep(&home, &picked(&home));
    let setup = Parts {
        prepare: keeps_download,
        ..parts()
    };
    let mut run = Run::start_with(&home, &FakeCheck::default(), setup);
    ready(&mut run);
    let stood = play_until_half(&mut run);
    assert!(stood > 700, "{stood}");
    cancel_and_stop(&mut run, "stopped");

    // With the kept download still there, the next Play starts at the same share.
    let kept = plan_share(&mut run, "the plan with the kept download");
    assert!(kept >= stood, "the bar went back from {stood} to {kept}");
    cancel_and_stop(&mut run, "stopped again");

    run.handle(Event::ShowSection(Section::Storage));
    // CLEAR is off until the sizes are counted.
    run.until("Storage counted", |screen| {
        screen.page == Page::Settings(Section::Storage)
            && !screen.storage.counting
            && screen.storage.blocked.is_none()
    });
    run.handle(Event::ClearStorage(StorageClear::DownloadedUpdates));
    run.until("the downloads cleared", |screen| {
        screen.page == Page::Settings(Section::Storage)
            && screen.storage.clearing.is_none()
            && !screen.storage.lines.is_empty()
    });
    let data = home.folders().data;
    assert!(
        !data.join("tools/proton/.1.0.work").exists(),
        "the kept download was not cleared"
    );
    assert_eq!(fetch::have(&data, &kept_package()), 0);

    run.handle(Event::Back);
    run.until("Play", |screen| screen.page == Page::Main);
    let gone = plan_share(&mut run, "the plan without the kept download");
    assert!(
        gone < stood,
        "the bar stood at {gone} without the kept download, not below {stood}"
    );
    cancel_and_stop(&mut run, "stopped once more");
}

/// A setup that leaves part of `SDL3.dll`'s download on the disk, then waits to be cancelled. More
/// of it came in after the last it told, and the shader compiler's file, whole when it told of it,
/// was cleared since, as one that turns out wrong is.
fn leaves_sdl3_download(
    data: &DataFolder,
    files: &Files,
    _host: &Host,
    cancel: &Cancel,
    report: &mut dyn FnMut(SetupEvent),
) -> Result<Ready, SetupError> {
    report(fetching(
        Part::ControllerSupport,
        FetchStep::Downloading,
        SDL3_KEPT / 2,
        files.sdl3.size,
    ));
    let cabinet = files.shader_compiler.size;
    report(fetching(
        Part::ShaderCompiler,
        FetchStep::Checking,
        cabinet,
        cabinet,
    ));
    leave_download(data, &files.sdl3, SDL3_KEPT);
    while !cancel.is_cancelled() {
        thread::sleep(Duration::from_millis(10));
    }
    Err(SetupError::Cancelled)
}

/// After Cancel and after a restart the first-start line counts the bytes the kept download no
/// longer needs, and after Downloads is cleared in Storage it counts the whole package again.
#[test]
fn the_first_start_line_counts_a_kept_download_after_a_cancel_a_restart_and_a_clear() {
    let home = Home::new("real-run-kept-line");
    keep(&home, &picked(&home));
    let counted = Readiness {
        checked: true,
        have: SDL3_KEPT,
        total: FIRST_PLAY,
    };
    {
        let mut run = Run::start_with(
            &home,
            &FakeCheck::default(),
            Parts {
                prepare: leaves_sdl3_download,
                ..parts()
            },
        );
        ready(&mut run);
        run.handle(Event::Play);
        run.until("SDL3 downloading", |screen| {
            matches!(screen.stage, Stage::Getting(_))
        });
        assert_eq!(cancel_and_stop(&mut run, "stopped").ready, counted);
    }

    let mut run = Run::start_with(&home, &FakeCheck::default(), parts());
    let restarted = ready(&mut run);
    assert_eq!(restarted.ready, counted);
    assert_eq!(
        restarted.ready.total - restarted.ready.have,
        FIRST_PLAY - SDL3_KEPT,
        "the bytes the line under Play names after a restart"
    );

    run.handle(Event::ShowSection(Section::Storage));
    // CLEAR is off until the sizes are counted.
    run.until("Storage counted", |screen| {
        screen.page == Page::Settings(Section::Storage)
            && !screen.storage.counting
            && screen.storage.blocked.is_none()
    });
    run.handle(Event::ClearStorage(StorageClear::DownloadedUpdates));
    let cleared = run.until("the cleared downloads counted", |screen| {
        screen.page == Page::Settings(Section::Storage)
            && screen.storage.clearing.is_none()
            && !screen.storage.lines.is_empty()
            && screen.ready.have == 0
    });
    assert_eq!(
        cleared.ready,
        Readiness {
            checked: true,
            have: 0,
            total: FIRST_PLAY,
        }
    );
    assert_eq!(
        cleared.ready.total - cleared.ready.have,
        FIRST_PLAY,
        "the bytes the line under Play names after the clear"
    );
    assert!(
        !home.folders().data.join("tools/sdl3/.3.4.22.work").exists(),
        "the kept download was not cleared"
    );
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
            is_here: false,
            download: 2_000_000,
            size: 2_000_000,
        },
        Planned {
            part: Part::WindowsFolder,
            version: String::new(),
            is_here: false,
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
