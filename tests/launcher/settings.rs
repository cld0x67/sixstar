//! More settings and Logs: the pages open and close without changing the rest, and each value
//! comes from the settings file and goes back to it.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::time::{Duration, Instant, SystemTime};

use sixstar::engine::hardware::Sandbox;
use sixstar::engine::state::{ExtraFolder, Proton, Settings};
use sixstar::ui::{Access, Event, LogText, Page, ProtonSwitch, Screen, Section, Stage, Variable};

use crate::{FakeCheck, Home, Run};

fn checked(run: &mut Run) -> Screen {
    run.until("the check answered", |screen| {
        screen.stage != Stage::Checking
    })
}

#[test]
fn pages_open_and_close_and_leave_the_rest_as_it_was() {
    let home = Home::new("pages");
    let mut run = Run::start(&home, &FakeCheck::default());
    let main = checked(&mut run);
    let on_page = |page| Screen {
        page,
        ..main.clone()
    };
    for (event, page) in [
        (Event::OpenSettings, Page::Settings(Section::Proton)),
        (
            Event::ShowSection(Section::Updates),
            Page::Settings(Section::Updates),
        ),
        (Event::Back, Page::Main),
        // More settings opens where the person left it.
        (Event::OpenSettings, Page::Settings(Section::Updates)),
        (Event::Back, Page::Main),
    ] {
        run.handle(event.clone());
        let shown = run.until(&format!("{event:?}"), |screen| screen.page == page);
        assert_eq!(shown, on_page(page), "{event:?}");
    }
    run.handle(Event::OpenLogs);
    let logs = run.until("Logs", |screen| screen.page == Page::Logs);
    assert_eq!(logs.logs.runs, []);
    run.handle(Event::Back);
    assert_eq!(run.until("back", |screen| screen.page == Page::Main), main);
}

#[test]
fn values_come_from_the_settings_file_and_go_back_to_it() {
    let home = Home::new("values");
    let mut kept = Settings::default();
    kept.hdr = true;
    kept.extra_variables = BTreeMap::from([("LARP_HDR".to_owned(), "1".to_owned())]);
    kept.extra_folders = vec![ExtraFolder::new(home.root.join("shots"), true)];
    kept.daily_update_check = false;
    kept.save(&home.folders().config)
        .expect("save the settings");

    let mut run = Run::start(&home, &FakeCheck::default());
    let shown = checked(&mut run).more;
    assert_eq!(
        shown.proton.on,
        [ProtonSwitch::Hdr, ProtonSwitch::Ntsync].into()
    );
    assert_eq!(
        shown.proton.variables,
        [Variable {
            name: "LARP_HDR".into(),
            value: "1".into()
        }]
    );
    assert!(shown.proton.changed);
    assert_eq!(shown.folders.extra.len(), 1);
    assert_eq!(shown.folders.extra[0].path, home.root.join("shots"));
    assert!(shown.folders.extra[0].writable);
    assert_eq!(shown.folders.data_folder, Some(home.folders().data));
    assert!(shown.folders.changed);
    assert!(!shown.updates.daily);
    assert!(shown.updates.changed);
    assert!(!shown.advanced.sandbox_off);
    assert!(!shown.advanced.changed);

    for event in [
        Event::ProtonSwitch(ProtonSwitch::Hdr, false),
        Event::ProtonSwitch(ProtonSwitch::Ntsync, false),
        Event::ProtonSwitch(ProtonSwitch::RawInput, true),
        Event::RemoveVariable(0),
        Event::AddVariable(Variable {
            name: "LARP_FRAME_RATE".into(),
            value: "40".into(),
        }),
        Event::ExtraWritable(0, false),
        Event::DailyCheck(true),
        Event::SandboxOff(true),
    ] {
        run.handle(event);
    }
    let shown = run.until("every change", |screen| screen.more.advanced.sandbox_off);
    assert!(shown.more.advanced.changed);
    assert!(!shown.more.updates.changed);
    let settings = home.settings();
    assert!(!settings.hdr);
    assert!(!settings.ntsync);
    assert_eq!(
        settings.wayland_driver_options,
        BTreeMap::from([("WAYLANDDRV_RAWINPUT".to_owned(), "1".to_owned())])
    );
    assert_eq!(
        settings.extra_variables,
        BTreeMap::from([("LARP_FRAME_RATE".to_owned(), "40".to_owned())])
    );
    assert!(!settings.extra_folders[0].writable);
    assert!(settings.daily_update_check);
    assert!(settings.sandbox_off);

    for section in Section::ALL {
        run.handle(Event::Recommended(section));
    }
    let shown = run.until("all recommended", |screen| {
        let more = &screen.more;
        !(more.proton.changed
            || more.folders.changed
            || more.updates.changed
            || more.advanced.changed)
    });
    assert!(!shown.more.advanced.sandbox_off);
    assert!(shown.more.proton.on.contains(&ProtonSwitch::Ntsync));
    let mut recommended = Settings::default();
    let settings = home.settings();
    recommended.game_folder.clone_from(&settings.game_folder);
    assert_eq!(settings.hdr, recommended.hdr);
    assert_eq!(settings.ntsync, recommended.ntsync);
    assert_eq!(settings.extra_variables, recommended.extra_variables);
    assert_eq!(settings.extra_folders, recommended.extra_folders);
    assert_eq!(settings.sandbox_off, recommended.sandbox_off);
}

#[test]
fn sandbox_off_stops_asking_the_check_about_the_sandbox() {
    let home = Home::new("sandbox-off");
    let check = FakeCheck::default();
    let mut run = Run::start(&home, &check);
    checked(&mut run);
    run.handle(Event::SandboxOff(true));
    run.until("off", |screen| screen.more.advanced.sandbox_off);
    // A check that changes nothing on the screen shows no new one: ask the check itself.
    wait_for(|| {
        check
            .asked()
            .last()
            .is_some_and(|needs| matches!(needs.sandbox, Sandbox::Off))
    });
}

/// The real sound server changes what the sandbox's sound needs, so the check is asked again when
/// the option or the sound switch moves it.
#[test]
fn the_real_sound_server_asks_the_check_again_for_the_sound() {
    let home = Home::new("real-sound-server-check");
    let check = FakeCheck::default();
    let mut run = Run::start(&home, &check);
    checked(&mut run);
    assert_eq!(check.asked().len(), 1);
    assert!(!check.asked()[0].real_sound_server);

    run.handle(Event::RealSoundServer(true));
    run.until("on", |screen| {
        screen.more.advanced.real_sound_server == Some(true)
    });
    wait_for(|| {
        check
            .asked()
            .last()
            .is_some_and(|needs| needs.real_sound_server)
    });

    // With Sound off the sandbox runs its own sound system again, silent.
    run.handle(Event::Allow(Access::Sound, false));
    run.until("sound off", |screen| {
        !screen.allowed.contains(&Access::Sound)
    });
    wait_for(|| {
        check
            .asked()
            .last()
            .is_some_and(|needs| !needs.real_sound_server)
    });

    run.handle(Event::Allow(Access::Sound, true));
    run.until("sound on", |screen| screen.allowed.contains(&Access::Sound));
    wait_for(|| {
        check
            .asked()
            .last()
            .is_some_and(|needs| needs.real_sound_server)
    });

    run.handle(Event::Recommended(Section::Advanced));
    run.until("back to recommended", |screen| {
        screen.more.advanced.real_sound_server == Some(false)
    });
    wait_for(|| {
        check
            .asked()
            .last()
            .is_some_and(|needs| !needs.real_sound_server)
    });
}

#[test]
fn variable_the_table_does_not_take_is_not_kept() {
    let home = Home::new("refused-variable");
    let mut run = Run::start(&home, &FakeCheck::default());
    checked(&mut run);
    for (name, value) in [("HOME", "/tmp"), ("LARP_HDR", "7"), ("LARP_HDR=1", "1")] {
        run.handle(Event::AddVariable(Variable {
            name: name.into(),
            value: value.into(),
        }));
    }
    run.handle(Event::ProtonSwitch(ProtonSwitch::Ntsync, false));
    let shown = run.until("ntsync", |screen| {
        !screen.more.proton.on.contains(&ProtonSwitch::Ntsync)
    });
    assert_eq!(shown.more.proton.variables, []);
    assert_eq!(home.settings().extra_variables, BTreeMap::new());

    // Any name and value the table takes is kept.
    for (name, value) in [("LARP_HDR", "1"), ("RADV_DEBUG", "bvh4")] {
        run.handle(Event::AddVariable(Variable {
            name: name.into(),
            value: value.into(),
        }));
    }
    run.until("both kept", |screen| {
        screen.more.proton.variables.len() == 2
    });
    assert_eq!(
        home.settings().extra_variables,
        BTreeMap::from([
            ("LARP_HDR".to_owned(), "1".to_owned()),
            ("RADV_DEBUG".to_owned(), "bvh4".to_owned()),
        ])
    );
}

#[test]
fn back_to_recommended_turns_the_sandbox_on_and_asks_after_it_again() {
    let home = Home::new("recommended-sandbox");
    let check = FakeCheck::default();
    let mut run = Run::start(&home, &check);
    checked(&mut run);
    run.handle(Event::SandboxOff(true));
    run.until("off", |screen| screen.more.advanced.sandbox_off);
    wait_for(|| {
        check
            .asked()
            .last()
            .is_some_and(|needs| matches!(needs.sandbox, Sandbox::Off))
    });
    run.handle(Event::Recommended(Section::Advanced));
    run.until("on", |screen| !screen.more.advanced.sandbox_off);
    wait_for(|| {
        check
            .asked()
            .last()
            .is_some_and(|needs| matches!(needs.sandbox, Sandbox::Works))
    });
    assert!(!home.settings().sandbox_off);
}

#[test]
fn an_installed_proton_can_be_chosen_again_after_the_tested_one() {
    let home = Home::new("installed-proton");
    let installed = home.root.join("GE-Proton11-20");
    crate::more::proton(&installed, Some(crate::more::STEAM_RUNTIME_4));
    let mut kept = Settings::default();
    kept.proton = Proton::installed(installed.clone());
    kept.save(&home.folders().config)
        .expect("save the settings");

    let mut run = Run::start(&home, &FakeCheck::default());
    let proton = checked(&mut run).more.proton;
    let names: Vec<&str> = proton
        .builds
        .iter()
        .map(|build| build.name.as_str())
        .collect();
    assert_eq!(
        (names.len(), names[1], proton.chosen),
        (2, "GE-Proton11-20", 1)
    );
    for (index, wanted) in [(0, Proton::tested()), (1, Proton::installed(installed))] {
        run.handle(Event::PickProton(index));
        let shown = run.until("picked", |screen| screen.more.proton.chosen == index);
        assert_eq!(shown.more.proton.builds.len(), 2);
        assert_eq!(home.settings().proton, wanted);
    }
}

#[test]
fn updates_name_the_proton_in_use() {
    let home = Home::new("versions");
    let mut run = Run::start(&home, &FakeCheck::default());
    let shown = checked(&mut run);
    assert_eq!(shown.more.updates.launcher, env!("CARGO_PKG_VERSION"));
    // The built-in signed list names one larp for every card on Linux.
    assert_eq!(shown.more.updates.larp.as_deref(), Some("v1.3.1"));
    assert_eq!(
        shown.more.updates.proton.as_ref(),
        shown.more.proton.builds.first().map(|build| &build.name)
    );
    assert!(shown.more.updates.proton.is_some());
}

/// Waits up to 20 s for what a screen cannot show, such as what the check was asked.
fn wait_for(done: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !done() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(done());
}

#[test]
fn logs_list_the_run_logs_newest_first_and_read_the_chosen_one() {
    let home = Home::new("logs");
    let logs = home.folders().data.join("logs");
    fs::create_dir_all(&logs).expect("create the log folder");
    // A run's time is when its log was made, not when it last wrote: the older run wrote last.
    let before = SystemTime::now();
    let older = logs.join("sixstar-run-000001.log");
    fs::write(&older, "the older run\n").expect("write a run log");
    std::thread::sleep(Duration::from_millis(20));
    fs::write(
        logs.join("sixstar-run-000002.log"),
        "the newer run\nits last line",
    )
    .expect("write a run log");
    std::thread::sleep(Duration::from_millis(20));
    File::options()
        .write(true)
        .open(&older)
        .and_then(|file| file.set_modified(SystemTime::now()))
        .expect("date the older run log");
    let after = SystemTime::now();
    // Not a run log of the launcher's.
    fs::write(logs.join("notes.log"), "the person's own").expect("write another file");

    let mut run = Run::start(&home, &FakeCheck::default());
    checked(&mut run);
    run.handle(Event::OpenLogs);
    let shown = run.until("the newest log read", |screen| {
        matches!(screen.logs.text, LogText::Read(_))
    });
    assert_eq!(shown.page, Page::Logs);
    let started: Vec<SystemTime> = shown.logs.runs.iter().map(|run| run.started).collect();
    assert_eq!(started.len(), 2);
    // The file system's clock runs in coarser steps than the test's.
    let slack = Duration::from_secs(1);
    assert!(
        started[0] > started[1] && started[1] + slack >= before && started[0] <= after + slack,
        "{started:?} between {before:?} and {after:?}"
    );
    assert_eq!(shown.logs.chosen, 0);
    let LogText::Read(lines) = &shown.logs.text else {
        unreachable!("read")
    };
    assert_eq!(
        (0..lines.len())
            .filter_map(|index| lines.line(index))
            .collect::<Vec<_>>(),
        ["the newer run", "its last line"]
    );

    run.handle(Event::PickLog(1));
    let shown = run.until("the older log read", |screen| {
        screen.logs.chosen == 1 && matches!(screen.logs.text, LogText::Read(_))
    });
    let LogText::Read(lines) = &shown.logs.text else {
        unreachable!("read")
    };
    assert_eq!(lines.line(0), Some("the older run"));
    assert_eq!(lines.len(), 1);
}
